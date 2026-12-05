//! 客户端自更新：两种产物各一份当前发布声明、一份工件、一份安装授权。
//!
//! 「客户端包」与「启动器」是两种产物，各有自己的声明、工件与提交器，但四件事的
//! 表达方式相同：
//!
//! - 当前发布：`Declaration`（版本 + 摘要 + 地址 + 说明 + 自动策略）。同一份
//!   （版本与摘要相同）只刷新地址、说明与策略；身份变化或撤回时整份作废。
//! - 工件：`Artifact`（没有 / 已校验暂存 / 已提交待交接 / 失败）。工件只属于
//!   产生它的那份声明：任务带着版本与摘要回来，对不上就不算数。
//! - 安装授权：`Grant`（无 / 手动 / 自动）。授权只活到声明变化为止；自动授权在
//!   策略关掉或内容失败用完之后失效，不能再提交。
//! - 提交：客户端包把固定名上的包交给启动器（A/B 交接），启动器原地替换自己的
//!   文件。两者都只在授权成立且工件验证通过之后、持安装锁的短阶段里发生。
//!
//! 后台线程只做「下载 + 校验」并把结果交回引擎；提交由引擎按当下的声明与授权
//! 决定并在引擎线程里执行，撤回、策略变化与身份变化因此立刻作用于「要不要装」。
//!
//! 固定路径 `<root>/update.tar.zst` 仍是客户端包「请安装」的唯一信号，但只有真正要
//! 交接时才从暂存件改名过去；拿不到安装根写权只延期提交，已校验的暂存件不重下。
//! 「工件已就绪」与「安装事务已接收」是两件事：改名成固定名只说明前者，拉起启动器
//! 成功才说明后者。交接没被接收时工件与授权都留着，下一轮心跳只重试交接。
//!
//! 重试政策各不相同：客户端包按两类失败计数（传输满一轮清零并静默、内容累计到上限
//! 停手），启动器只在传输失败时下一拍重来、内容失败即停手；Windows 在收到声明时
//! 预取字节，Linux 等授权成立才下载。

use crate::log::Log;
use crate::run::Engine;
use crate::Cmd;
use mesh_install::{artifact, layout, version};
use mesh_remote as remote;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// 更新包上限，和启动器里的 200MB 对齐。
pub(crate) const MAX_UPDATE_BYTES: u64 = 200 << 20;
/// 一次下载的总超时。包只有几 MB，五分钟还没下完就是这条链路有问题；更长的超时
/// 会把「一拍心跳试一次」的节奏拖得名不副实。
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// 下载启动器的总超时。
const LAUNCHER_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// 内容失败（字节到手但摘要不符）累计到几次就不再自动尝试。
///
/// 这一类重试没有意义：同样的字节再下十遍还是对不上摘要，说明发布方给的摘要与包
/// 本身不一致。停手等重启、手动重试或新包。
pub(crate) const MAX_CONTENT_FAILURES: u32 = 5;
/// 传输失败（字节没到手）连续几次算一轮。
///
/// 网络会自己回来，所以不封顶；但一次断网里每拍心跳都试一遍只会刷日志，一轮之后
/// 静默一段时间再开新一轮。
pub(crate) const TRANSPORT_ROUND: u32 = 10;
/// 一轮传输失败用完之后的静默时长。
pub(crate) const TRANSPORT_PAUSE: Duration = Duration::from_secs(10 * 60);
/// 下载与校验用的临时目录（Go 也叫 `update/`）。
const UPDATE_DIR: &str = "update";
/// 启动器工件的暂存文件名：固定名，属于产生它的那个任务。
const LAUNCHER_ARTIFACT: &str = "launcher.new";

/// 界面上的更新状态。这是 [`UpdateState`] 的投影，不是另存的一份进度：
/// 没有声明即 `Idle`，在下载即 `Downloading`，工件失败即 `Failed`，其余 `Ready`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Downloading,
    Ready,
    /// 试过、失败了，但还会自己再试（传输失败没满一轮、内容失败没满上限）。
    Retrying,
    /// 不会自己好了：内容失败用完了上限，或交接没被接收。要人看。
    Failed,
}

impl Phase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "",
            Phase::Downloading => "downloading",
            Phase::Ready => "ready",
            Phase::Retrying => "retrying",
            Phase::Failed => "error",
        }
    }
}

/// 一份已经验过签的当前发布声明：客户端包与启动器各存一份。
///
/// 「是不是同一份」由版本与摘要决定；同一份重新下发时只刷新地址、说明与自动策略。
/// 发布方搬了地址，客户端还按旧地址重试就永远下不到；策略从手动变成自动也要立刻
/// 生效，不能被「这一份已经试过」挡住。
#[derive(Debug, Clone)]
pub(crate) struct Declaration {
    pub version: String,
    pub url: String,
    /// 界面上的更新说明；启动器没有这一项，留空。
    pub notes: String,
    pub sha256: String,
    /// 当前策略是否允许自动安装：服务端开关与本机否决合起来的结果。
    pub auto: bool,
}

/// 一次下载为什么失败。判据只有一条：字节到手没有。
///
/// 没到手（连不上、超时、半路断、HTTP 错、本地读不了）归传输：环境问题会自己好，
/// 值得一直试。到手但对不上摘要归内容：再下一百遍也是这一份，试到上限就停。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Transport,
    Content,
}

/// 下载失败：分类 + 给人看的原因原文。
#[derive(Debug, Clone)]
pub struct DownloadError {
    pub kind: FailureKind,
    pub message: String,
}

impl DownloadError {
    fn transport(message: String) -> Self {
        Self {
            kind: FailureKind::Transport,
            message,
        }
    }

    fn content(message: String) -> Self {
        Self {
            kind: FailureKind::Content,
            message,
        }
    }
}

/// 本地工件的准备状态。
#[derive(Debug, Clone, Default)]
pub(crate) enum Artifact {
    /// 还没有可用的本地包。
    #[default]
    None,
    /// 已下载并校验，暂存在 `.part`：等安装根写权或等授权。
    Staged(PathBuf),
    /// 已提交成固定名 `update.tar.zst`：安装信号已就位，等交接被接收。
    ///
    /// `error` 是最近一次交接没被接收的原因，空串表示这一轮还没试过。工件本身保持
    /// 可用：下一轮心跳只重试交接，不重下。
    Committed { error: String },
    /// 本份声明最近一次下载失败。次数不在这里：它们属于整份声明，要活过
    /// 「起任务 → 失败 → 重试」整段。`kind` 决定这个失败会不会自己再试。
    Failed { error: String, kind: FailureKind },
}

/// 安装授权：谁允许把当前声明装进本机。
///
/// 「是否已经处理过」不另设标志：提交成功会清掉声明与授权，失败则留着授权让下一拍
/// 心跳接着试，只有内容失败用完上限才撤掉自动授权。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Grant {
    #[default]
    None,
    Manual,
    Auto,
}

/// 客户端包的全部状态：声明、任务、工件、授权，没有一个是另一个的别名。
#[derive(Default)]
pub(crate) struct UpdateState {
    /// 当前发布声明；`None` 即没有。
    pub declaration: Option<Declaration>,
    /// 正在跑的下载任务。任何时刻最多一个：两个线程写同一个 `.part` 只会互相截断。
    pub task: Option<DownloadTask>,
    pub artifact: Artifact,
    /// 当前声明的安装授权；声明变化时随之清空。
    pub grant: Grant,
    /// 内容失败累计次数：这一份声明的字节对不上摘要几次了。到
    /// [`MAX_CONTENT_FAILURES`] 就停。
    ///
    /// 它必须活过「起任务 → 失败 → 重试」整段：起任务时清掉它，累计永远只剩第 1 次，
    /// 上限就不存在了。只有换声明才清零（手动重试是绕过上限一次，不改计数）。
    pub content_failures: u32,
    /// 传输失败连续次数，一轮之内。满 [`TRANSPORT_ROUND`] 就清零并静默一段时间。
    pub transport_failures: u32,
    /// 一轮传输失败用完之后的静默截止时刻。到点由下一次心跳接着试，不单独计时。
    pub paused_until: Option<Instant>,
}

impl UpdateState {
    /// 界面上的进度。
    pub(crate) fn phase(&self) -> Phase {
        match (&self.declaration, &self.artifact) {
            (None, _) => Phase::Idle,
            (Some(_), _) if self.task.is_some() => Phase::Downloading,
            // 内容失败用完上限就不会自己好了；传输失败与还没满的内容失败都不算停手。
            (
                Some(_),
                Artifact::Failed {
                    kind: FailureKind::Content,
                    ..
                },
            ) if self.exhausted() => Phase::Failed,
            (Some(_), Artifact::Failed { .. }) => Phase::Retrying,
            // 包已就绪、安装事务没接收：失败要给人看，工件仍可重试。
            (Some(_), Artifact::Committed { error }) if !error.is_empty() => Phase::Failed,
            (Some(_), _) => Phase::Ready,
        }
    }

    /// 内容失败已经用完上限：这一份声明在本次运行里不再自动尝试。
    pub(crate) fn exhausted(&self) -> bool {
        self.content_failures >= MAX_CONTENT_FAILURES
    }

    /// 停在这一份声明上时，界面要显示的那句话。
    fn failure_text(&self, error: &str, kind: FailureKind) -> String {
        match kind {
            FailureKind::Transport if self.transport_failures > 0 => mesh_text::format(
                mesh_text::id::ENGINE_TEXT_DOWNLOAD_RETRYING,
                &[&self.transport_failures, &TRANSPORT_ROUND, &error],
            ),
            FailureKind::Transport => mesh_text::format(
                mesh_text::id::ENGINE_TEXT_DOWNLOAD_PAUSED,
                &[&TRANSPORT_ROUND, &(TRANSPORT_PAUSE.as_secs() / 60), &error],
            ),
            FailureKind::Content if self.exhausted() => mesh_text::format(
                mesh_text::id::ENGINE_TEXT_DOWNLOAD_ABANDONED,
                &[&self.content_failures, &error],
            ),
            FailureKind::Content => mesh_text::format(
                mesh_text::id::ENGINE_TEXT_DOWNLOAD_DIGEST_FAILED,
                &[&self.content_failures, &MAX_CONTENT_FAILURES, &error],
            ),
        }
    }

    /// 界面上要显示的错误行。
    pub(crate) fn error(&self) -> &str {
        match &self.artifact {
            Artifact::Failed { error, .. } | Artifact::Committed { error } => error,
            _ => "",
        }
    }

    /// 撤回当前声明：授权、失败次数与工件一起作废。在跑的任务留着——线程取消
    /// 不了，它的完成消息回来时身份已经对不上，只会清掉自己的临时文件。
    fn withdraw(&mut self, root: &Path) {
        self.declaration = None;
        self.grant = Grant::None;
        self.content_failures = 0;
        self.transport_failures = 0;
        self.paused_until = None;
        self.discard_artifact(root);
    }

    /// 丢掉手上的工件：只删引擎自己创建、安装事务还没接手的那一份。
    fn discard_artifact(&mut self, root: &Path) {
        match std::mem::take(&mut self.artifact) {
            Artifact::Staged(part) => {
                let _ = std::fs::remove_file(part);
            }
            // 交接没被接收时，固定路径上的包与它的摘要都是引擎自己放的：撤回要把
            // 它们一起撤掉，否则下一轮安装事务会装一个已经不再被授权的版本。
            Artifact::Committed { .. } => {
                let _ = std::fs::remove_file(root.join(layout::UPDATE_FILE));
                let _ = std::fs::remove_file(root.join(layout::UPDATE_DIGEST));
            }
            Artifact::None | Artifact::Failed { .. } => {}
        }
        self.artifact = Artifact::None;
    }
}

/// 一次下载任务的标识。
///
/// `gen` 是代次，不是声明身份：同一份声明重下、或者下载中换了声明，都会起一个
/// 不同的任务。完成消息带着它回来，引擎据此判断「这条结果还算数吗」；版本与摘要
/// 说明它属于哪一份声明。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadTask {
    pub gen: u64,
    pub version: String,
    pub sha256: String,
}

/// 启动器槽位的本地状态：盘上的事实，加上当前声明、工件与授权。
///
/// 与 [`UpdateState`] 分开：两种产物各有自己的声明与工件，提交器也不同——这里是
/// 原地替换，客户端包是交给启动器的 A/B 交接。
#[derive(Default)]
pub(crate) struct LauncherState {
    /// 安装根下这份启动器的完整摘要。
    pub installed_sum: String,
    /// 盘上这份启动器自报的版本号；读不到就是 None，那时不判降级。
    pub installed_version: Option<String>,
    /// 当前发布声明；`None` 即没有。
    pub declaration: Option<Declaration>,
    /// 正在跑的下载与校验任务。
    pub task: Option<DownloadTask>,
    /// 当前声明的工件。
    pub artifact: Artifact,
    /// 当前声明的安装授权。
    pub grant: Grant,
}

impl LauncherState {
    /// 启动时读一次盘上的事实：安装根里那份启动器的摘要，与它自报的版本号。
    ///
    /// 只在这一个地方读：之后由替换结果更新（[`Engine::on_launcher_result`]）。
    /// 记下的是「盘上那份」，不是正在跑的那一份——两者只在没有替换过时相同。
    pub(crate) fn read(root: &Path, data: &Path) -> LauncherState {
        let installed_sum =
            artifact::digest_file(&root.join(mesh_install::platform::launcher_name()))
                .unwrap_or_default();
        // 版本号与摘要一起写在数据根：安装根在 `%ProgramFiles%` 下，启动器以普通权限
        // 运行，往那里写会失败，然后每一轮心跳都因为「没有记录」而无条件替换一次。
        // 只有记录里的摘要就是盘上这一份时，那条版本号才描述真正在跑的文件；否则
        // 是一次替换之后、新启动器还没跑过的窗口，宁可不判降级，也不能按旧版本号
        // 把一份更新的启动器挡回去。
        let installed_version = layout::read_launcher_record(data)
            .filter(|record| record.sha256.eq_ignore_ascii_case(&installed_sum))
            .map(|record| record.version);
        LauncherState {
            installed_sum,
            installed_version,
            ..LauncherState::default()
        }
    }

    /// 盘上已经是这一份：不需要声明，也不需要再替换。
    fn installed(&self, sha256: &str) -> bool {
        self.installed_sum.eq_ignore_ascii_case(sha256)
    }

    /// 这条任务结果还算不算数：声明还在，且版本与摘要都对得上。
    fn accepts(&self, task: &DownloadTask) -> bool {
        self.declaration.as_ref().is_some_and(|declaration| {
            declaration.version == task.version
                && declaration.sha256.eq_ignore_ascii_case(&task.sha256)
        })
    }

    /// 撤回当前声明：授权与工件一起作废。在跑的任务留着——线程取消不了，它的
    /// 完成消息回来时身份已经对不上，只会清掉自己的临时文件。
    fn withdraw(&mut self) {
        self.declaration = None;
        self.grant = Grant::None;
        self.discard_artifact();
    }

    /// 丢掉引擎自己创建、还没被提交的那一份暂存件。
    fn discard_artifact(&mut self) {
        if let Artifact::Staged(part) = std::mem::take(&mut self.artifact) {
            let _ = std::fs::remove_file(part);
        }
        self.artifact = Artifact::None;
    }
}

/// 后台下载任务的结论：只有「下载并校验」的结果，提交由引擎自己决定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherResult {
    /// 工件已下载并校验，暂存在路径上，等引擎按当前声明与授权提交。
    Staged { path: PathBuf },
    /// 下载或校验失败：`kind` 决定下一拍是否还试这一份。
    Failed { kind: FailureKind, error: String },
}

/// 一轮心跳里「客户端包这一项」的结论。
///
/// `Ignore` 与 `Reject` 的分界是责任方：前者是本机策略（不比当前新、这一版失败
/// 次数已经用完），服务端声明的发布仍然成立，手上的声明与授权不该被它带动；后者
/// 是声明本身不成立（版本号非法、地址不是绝对地址、摘要缺失、签名不过），此刻
/// 服务端说的「当前发布」已经不可信，旧声明不能借它继续被推进。
enum Verdict {
    Accept(Declaration),
    Ignore,
    Reject,
}

impl Engine {
    /// 记下服务端报告的客户端发布。
    ///
    /// 服务端不再提供（`None`）或给出一个不成立的声明都是撤回：声明、授权与工件
    /// 一起作废，不让旧任务的结果续命，也不让上一次的授权继续指向一个已经不存在的
    /// 当前发布。
    pub(crate) fn declare_package(&mut self, info: Option<&remote::UpdateInfo>) {
        let Some(info) = info else {
            self.clear_stale_update();
            return;
        };
        let declaration = match self.verified_package(info) {
            Verdict::Accept(declaration) => declaration,
            Verdict::Ignore => return,
            Verdict::Reject => {
                self.clear_stale_update();
                return;
            }
        };
        // 判重只有这里：服务端每轮心跳都带完整的一份，「这份我已经验过」由版本与
        // 摘要决定——与下载进度无关，下载中、失败、已暂存都还是同一份。同一份只刷新
        // 地址、说明与策略：工件、授权与失败次数都不动，它们按版本与摘要认这一份。
        if let Some(current) = self.update.declaration.as_mut() {
            if current.version == declaration.version
                && current.sha256.eq_ignore_ascii_case(&declaration.sha256)
            {
                current.url = declaration.url;
                current.notes = declaration.notes;
                current.auto = declaration.auto;
                return;
            }
        }
        self.start_package(declaration);
    }

    /// 校验客户端包的发布声明；不成立就记一行并让调用方撤回旧声明。
    fn verified_package(&mut self, info: &remote::UpdateInfo) -> Verdict {
        // 版本号会被拼进安装目录里的路径，先按 layout 的规则挡掉非法值。
        if !version::valid(&info.version) {
            let shown = format!("{:?}", info.version);
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_IGNORE_INVALID_VERSION, &[&shown]),
            );
            return Verdict::Reject;
        }
        // 降级防护：发布记录被指回旧包时不要跟着往回装。
        if !self.config.self_version.is_empty()
            && !version::is_newer(&info.version, &self.config.self_version)
        {
            self.logf(
                "app",
                &mesh_text::format(
                    mesh_text::id::ENGINE_LOG_IGNORE_NOT_NEWER,
                    &[&info.version, &self.config.self_version],
                ),
            );
            return Verdict::Ignore;
        }
        let failures = mesh_install::failures::Failures::load(&self.config.data);
        if failures.exhausted(&info.version) {
            self.logf(
                "app",
                &mesh_text::format(
                    mesh_text::id::ENGINE_LOG_SKIP_FAILED_VERSION,
                    &[&info.version, &failures.count(&info.version)],
                ),
            );
            return Verdict::Ignore;
        }
        if !self.authentic_release(
            remote::signing::SLOT_CLIENT,
            &info.version,
            &info.url,
            &info.sha256,
            &info.signature,
            mesh_text::id::ENGINE_LOG_UPDATE_SIGNATURE_INVALID,
        ) {
            return Verdict::Reject;
        }
        Verdict::Accept(Declaration {
            version: info.version.clone(),
            url: info.url.clone(),
            notes: info.notes.clone(),
            sha256: info.sha256.clone(),
            auto: info.auto_update && !self.config.auto_update_disabled,
        })
    }

    /// 两种产物共用的发布真实性校验：绝对地址、完整摘要、发布方签名。
    ///
    /// 摘要只证明内容没被换过，签名才证明它出自发布方；地址与摘要不是发布方的
    /// 承诺时，下载和替换都不该发生。
    fn authentic_release(
        &mut self,
        slot: &str,
        version: &str,
        url: &str,
        sha256: &str,
        signature: &str,
        invalid_signature: &'static str,
    ) -> bool {
        // 契约里地址一律是绝对地址；不是就记一句，不去猜。
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            let shown = format!("{url:?}");
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_UPDATE_URL_NOT_ABSOLUTE, &[&shown]),
            );
            return false;
        }
        // 摘要必填：没有摘要就证明不了下载到的包就是发布的那一份。
        if !artifact::is_full_digest(sha256) {
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_IGNORE_NO_DIGEST, &[&version]),
            );
            return false;
        }
        if !remote::signing::verify_release_with(
            &self.release_key,
            slot,
            mesh_install::platform::id(),
            version,
            sha256,
            signature,
        ) {
            self.logf("app", mesh_text::get(invalid_signature));
            return false;
        }
        true
    }

    /// 换上一份新的客户端包声明。撤回、同版本重发与换版本走的是同一条状态迁移。
    fn start_package(&mut self, declaration: Declaration) {
        // 上一份声明的工件不再被授权：暂存件与未接收的固定包一起作废。
        // 在跑的下载任务留在原地：`.part` 只有一个，再起一个只会互相截断。
        let data = self.config.data.clone();
        self.update.discard_artifact(&data);
        self.update.content_failures = 0;
        self.update.transport_failures = 0;
        self.update.paused_until = None;
        self.update.grant = Grant::None;
        let version = declaration.version.clone();
        self.update.declaration = Some(declaration);
        if cfg!(windows) {
            // 安装发生在客户端退出之后，那时已经断网：先把字节抓到暂存区。
            self.prepare_package();
        } else {
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_UPDATE_READY_MANUAL, &[&version]),
            );
        }
    }

    /// 控制面不再提供客户端包（撤回）：把声明与授权显式清掉。
    pub(crate) fn clear_stale_update(&mut self) {
        let data = self.config.data.clone();
        self.update.withdraw(&data);
    }

    /// 身份换了：两种产物的发布声明、授权与工件一起作废。
    pub(crate) fn withdraw_releases(&mut self) {
        self.clear_stale_update();
        self.launcher.withdraw();
    }

    /// 用户点了“安装”（或面板上的重试）。
    pub(crate) fn apply_update(&mut self) -> Result<(), String> {
        if self.update.declaration.is_none() {
            // 只有一份启动器在等安装：这次点击已经兑现，不算「没东西可装」。
            if self.launcher.declaration.is_some() {
                return Ok(());
            }
            return Err(mesh_text::get(mesh_text::id::ENGINE_TEXT_NOTHING_TO_INSTALL).to_string());
        }
        // 手动重试重新开始计数：用户已经明确要求再来一轮，那一轮就该从零算。
        // 静默也一起结束，不必等它到期。
        if matches!(self.update.artifact, Artifact::Failed { .. }) {
            self.update.artifact = Artifact::None;
        }
        self.update.content_failures = 0;
        self.update.transport_failures = 0;
        self.update.paused_until = None;
        self.update.grant = Grant::Manual;
        self.apply_package()
    }

    /// 推进两种产物的更新：心跳、下载完成与启动器结果都只调这一个入口。
    ///
    /// 每种产物各走一遍同一条顺序：按声明与策略记下自动授权 → 有授权就准备并提交；
    /// 没有授权时只有 Windows 预取字节，Linux 等用户点安装。
    pub(crate) fn advance_update(&mut self) {
        self.advance_package();
        if let Some(api) = self.control.api() {
            self.advance_launcher(&api);
        }
    }

    /// 推进客户端包：先按策略确定授权，再交给提交路径。
    fn advance_package(&mut self) {
        let (auto, version) = match self.update.declaration.as_ref() {
            Some(declaration) => (declaration.auto, declaration.version.clone()),
            None => return,
        };
        // 自动授权：每份声明记一次；失败后授权留着，下一拍心跳接着试。
        if self.update.grant == Grant::None && auto && !self.update.exhausted() {
            self.update.grant = Grant::Auto;
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_AUTO_APPLY, &[&version]),
            );
        }
        // 自动授权在策略关掉或内容失败用完之后失效：这时不能再提交。
        if self.update.grant == Grant::Auto && (!auto || self.update.exhausted()) {
            self.update.grant = Grant::None;
        }
        if self.update.grant == Grant::None {
            // 没有授权：Windows 先抓字节，Linux 等用户点安装。
            if cfg!(windows) {
                self.prepare_package();
            }
            return;
        }
        if let Err(err) = self.apply_package() {
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_AUTO_APPLY_FAILED, &[&err]),
            );
        }
    }

    /// 授权成立时推进客户端包：准备工件、提交、交接。
    ///
    /// 「工件已就绪」与「安装事务已接收」在这里分开：改名成固定名只说明前者，
    /// 拉起启动器成功才说明后者。交接没被接收时工件与授权原样留着，下一轮心跳
    /// 只重试交接——已校验的字节不重下。
    fn apply_package(&mut self) -> Result<(), String> {
        let Some(declaration) = self.update.declaration.clone() else {
            return Ok(());
        };
        // 启动器替换还没结束：这一轮要拉起的正是那个正在被换掉的文件。延期交接，
        // 决策留在引擎里，不去猜两把锁的先后。要下载的分支不受影响。
        let ready = matches!(
            self.update.artifact,
            Artifact::Staged(_) | Artifact::Committed { .. }
        );
        if ready && self.launcher.task.is_some() {
            return Ok(());
        }
        let committed = match self.update.artifact.clone() {
            Artifact::Staged(part) => {
                // 拿不到安装根写权：延期提交，已验工件留在暂存区，绝不重下。
                let Some(owner) = self.own_install_root() else {
                    return Ok(());
                };
                let outcome = commit_package(&part, &self.config.data, &declaration.sha256);
                drop(owner);
                let committed = match outcome {
                    Ok(committed) => committed,
                    // 提交（改名）失败不是下载的事：暂存件留着，下一拍只重试提交。
                    Err(err) => {
                        self.logf("app", &err);
                        return Err(err);
                    }
                };
                // 工件已就绪：字节在固定路径上，从这一刻起不再属于暂存区。
                self.update.artifact = Artifact::Committed {
                    error: String::new(),
                };
                if committed.reused {
                    self.logf(
                        "app",
                        &mesh_text::format(
                            mesh_text::id::ENGINE_LOG_UPDATE_PACKAGE_REUSED,
                            &[&declaration.version],
                        ),
                    );
                } else {
                    self.logf(
                        "app",
                        &mesh_text::format(
                            mesh_text::id::ENGINE_LOG_DOWNLOADED_MANUAL_INSTALL,
                            &[&declaration.version],
                        ),
                    );
                }
                committed.path
            }
            // 上一轮已经提交过、只是交接没被接收：不再改名，直接重试交接。
            Artifact::Committed { .. } => self.config.data.join(layout::UPDATE_FILE),
            Artifact::None | Artifact::Failed { .. } => {
                self.prepare_package();
                return Ok(());
            }
        };
        match self.handoff(&committed, &declaration.version, &declaration.sha256) {
            Ok(()) => {
                // 安装事务已接收：工件与授权都归它，引擎不再持有；退出是交接的收尾。
                self.update.artifact = Artifact::None;
                self.update.grant = Grant::None;
                self.shutdown.run_and_exit(0)
            }
            Err(err) => {
                // 交接没被接收：保留已就绪的工件与失败事实，授权也留着；下一轮心跳
                // 再来一次，包已经在盘上，不需要重下。
                self.update.artifact = Artifact::Committed { error: err.clone() };
                Err(err)
            }
        }
    }

    /// 为当前声明准备本地工件：需要、且没有已验工件时才下载。
    ///
    /// 已有暂存件、已提交待交接的包或已有任务在跑就直接返回——已校验的字节不重下。
    /// 调用方负责判断这一份现在该不该准备：Linux 只在授权成立之后才调它。
    fn prepare_package(&mut self) {
        if self.update.task.is_some() {
            return;
        }
        let (version, url, sha256) = match self.update.declaration.as_ref() {
            Some(declaration) => (
                declaration.version.clone(),
                declaration.url.clone(),
                declaration.sha256.clone(),
            ),
            None => return,
        };
        if matches!(
            self.update.artifact,
            Artifact::Staged(_) | Artifact::Committed { .. }
        ) {
            return;
        }
        // 一轮传输失败用完后的静默：到点由下一次心跳接着试，不单独计时。
        if self
            .update
            .paused_until
            .is_some_and(|until| Instant::now() < until)
        {
            return;
        }
        // 内容失败用完上限就停；手动重试会把计数清零，所以这里不需要别的开关。
        if self.update.exhausted() {
            return;
        }
        let Some(api) = self.control.api() else {
            return;
        };
        self.next_task = self.next_task.wrapping_add(1);
        let task = DownloadTask {
            gen: self.next_task,
            version: version.clone(),
            sha256,
        };
        self.update.artifact = Artifact::None;
        self.update.task = Some(task.clone());
        self.logf(
            "app",
            &mesh_text::format(mesh_text::id::ENGINE_LOG_DOWNLOAD_STARTED, &[&version]),
        );
        let data = self.config.data.clone();
        let tx = self.self_tx.clone();
        let sent = task.clone();
        let spawned = thread::Builder::new()
            .name("mesh-download".to_string())
            .spawn(move || {
                let result = download_package(&api, &data, &url, &sent.sha256);
                let _ = tx.send(Cmd::Download { task: sent, result });
            });
        if spawned.is_err() {
            self.update.task = None;
            let message =
                mesh_text::get(mesh_text::id::ENGINE_TEXT_DOWNLOAD_THREAD_FAILED).to_string();
            self.note_download_failure(FailureKind::Transport, message);
        }
    }

    /// 一次下载失败：按来源记到各自的计数上。
    ///
    /// 传输失败只让「这一轮」加一，满一轮就清零并静默一段时间——网络会自己回来，
    /// 不值得为它停手；内容失败累计，满上限就停，因为同样的字节再下也是错的。
    /// 计数不放在工件里：起下载任务时工件会被清空，反推出来的次数永远只有 1。
    fn note_download_failure(&mut self, kind: FailureKind, error: String) {
        match kind {
            FailureKind::Transport => {
                self.update.transport_failures = self.update.transport_failures.saturating_add(1);
                if self.update.transport_failures >= TRANSPORT_ROUND {
                    self.update.transport_failures = 0;
                    self.update.paused_until = Some(Instant::now() + TRANSPORT_PAUSE);
                }
            }
            FailureKind::Content => {
                self.update.content_failures = self.update.content_failures.saturating_add(1);
            }
        }
        self.update.artifact = Artifact::Failed {
            error: self.update.failure_text(&error, kind),
            kind,
        };
        let version = self
            .update
            .declaration
            .as_ref()
            .map(|declaration| declaration.version.clone())
            .unwrap_or_default();
        self.logf(
            "app",
            &mesh_text::format(
                mesh_text::id::ENGINE_LOG_DOWNLOAD_FAILED,
                &[&version, &self.failure_counts(kind), &error],
            ),
        );
    }

    /// 日志里那个短计数：`连续 3/10` 或 `校验 2/5`。
    fn failure_counts(&self, kind: FailureKind) -> String {
        match kind {
            FailureKind::Transport if self.update.transport_failures == 0 => mesh_text::format(
                mesh_text::id::ENGINE_TEXT_TRANSPORT_ROUND,
                &[&TRANSPORT_ROUND, &TRANSPORT_ROUND],
            ),
            FailureKind::Transport => mesh_text::format(
                mesh_text::id::ENGINE_TEXT_TRANSPORT_ROUND,
                &[&self.update.transport_failures, &TRANSPORT_ROUND],
            ),
            FailureKind::Content => mesh_text::format(
                mesh_text::id::ENGINE_TEXT_CONTENT_COUNT,
                &[&self.update.content_failures, &MAX_CONTENT_FAILURES],
            ),
        }
    }

    /// 下载线程把包写到 `.part` 后回报。
    ///
    /// 只有「这条结果仍然属于当前声明、并且就是这个任务」时才接受：撤回、同版本
    /// 重发与换任务都会让旧结果失效，旧结果甚至不许留下任何文件。
    pub(crate) fn on_download(
        &mut self,
        task: DownloadTask,
        result: Result<PathBuf, DownloadError>,
    ) {
        if self.update.task.as_ref() != Some(&task) {
            // 不是手上这个任务（重复回报或早已作废）：只清它自己的临时文件。
            if let Ok(part) = &result {
                let _ = std::fs::remove_file(part);
            }
            return;
        }
        self.update.task = None;
        let current = self.update.declaration.as_ref().is_some_and(|declaration| {
            declaration.version == task.version
                && declaration.sha256.eq_ignore_ascii_case(&task.sha256)
        });
        match result {
            Ok(part) if current => {
                self.update.artifact = Artifact::Staged(part);
                let version = self
                    .update
                    .declaration
                    .as_ref()
                    .map(|declaration| declaration.version.clone())
                    .unwrap_or_default();
                self.logf(
                    "app",
                    &mesh_text::format(
                        mesh_text::id::ENGINE_LOG_DOWNLOADED_MANUAL_INSTALL,
                        &[&version],
                    ),
                );
            }
            Ok(part) => {
                // 任务跑完时声明已经换了或撤回：这份内容不再被授权。
                let _ = std::fs::remove_file(part);
            }
            Err(err) if current => self.note_download_failure(err.kind, err.message),
            Err(_) => {}
        }
        self.advance_update();
    }

    /// 把已提交的包交给启动器。返回 `Ok` 表示安装事务已被接收，调用方随即退出。
    ///
    /// 这里只回答「启动器有没有被拉起来」：拉不起来就是明确失败，工件与授权由调用方
    /// 保留重试；Windows 上客户端派生启动器之后立刻退出，安装是否真的成功由启动器
    /// 自己的确认与日志回答，客户端不再持有交接材料。
    ///
    /// 交接要带上客户端验过的那份整包摘要：包内清单只证明内容自洽，摘要才证明盘上
    /// 的字节还是被授权的那一份。Windows 走命令行；Unix 的摘要已经由
    /// [`commit_package`] 落在包旁边。
    fn handoff(&mut self, path: &Path, version: &str, sha256: &str) -> Result<(), String> {
        if cfg!(windows) {
            let launcher = self
                .config
                .root
                .join(mesh_install::platform::launcher_name());
            if !launcher.is_file() {
                let msg = mesh_text::format(
                    mesh_text::id::ENGINE_TEXT_LAUNCHER_MISSING,
                    &[&launcher.display()],
                );
                self.logf("app", &msg);
                return Err(msg);
            }
            let mut command = handoff_command(&launcher, path, sha256, &self.config.data);
            command.current_dir(&self.config.root);
            if let Err(err) = command.spawn() {
                let msg =
                    mesh_text::format(mesh_text::id::ENGINE_TEXT_LAUNCHER_START_FAILED, &[&err]);
                self.logf("app", &msg);
                return Err(msg);
            }
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_INSTALL_STARTED, &[&version]),
            );
            // 启动器已经起来了，退出由调用方做（必须先拉起再退出，否则装不上，F7）。
            return Ok(());
        }
        // Linux：客户端只负责把包与它的摘要放到安装根，解包与启动交给常驻启动器；
        // 正常退出即可。
        self.logf(
            "app",
            &mesh_text::format(mesh_text::id::ENGINE_LOG_HANDOFF_LAUNCHER, &[&version]),
        );
        Ok(())
    }

    /// 记下控制面公布的启动器，并把当前声明交给推进逻辑。
    ///
    /// 服务端不再提供（`None`）就是撤回：声明、授权与工件一起作废。
    pub(crate) fn apply_launcher(
        &mut self,
        api: &Arc<remote::Client>,
        info: Option<&remote::LauncherInfo>,
    ) {
        let Some(info) = info else {
            self.launcher.withdraw();
            return;
        };
        // 盘上已经是控制面公布的那一份：任何别的声明都是旧的，不再装。
        if self.launcher.installed(&info.sha256) {
            self.launcher.withdraw();
            return;
        }
        // 启动器以管理员权限替换自己，一次错误的替换要人工到场才能修好；所以这里
        // 和客户端包共用同一套真实性校验：地址、摘要与发布签名。
        if !self.authentic_release(
            remote::signing::SLOT_LAUNCHER,
            &info.version,
            &info.url,
            &info.sha256,
            &info.signature,
            mesh_text::id::ENGINE_LOG_LAUNCHER_SIGNATURE_INVALID,
        ) {
            // 服务端给的这一份不成立，它已经回答不了「当前发布是哪一份」：旧声明
            // 与旧授权跟着作废，不能在一条不再可信的声明上继续提交。
            self.launcher.withdraw();
            return;
        }
        let declaration = Declaration {
            version: info.version.clone(),
            url: info.url.clone(),
            notes: String::new(),
            sha256: info.sha256.clone(),
            auto: info.auto_update && !self.config.auto_update_disabled,
        };
        // 同一份（版本与摘要相同）：只刷新地址与策略。工件、授权与在跑的任务都不动，
        // 地址换了不必重下，策略从手动变成自动也要立刻生效。
        if let Some(current) = self.launcher.declaration.as_mut() {
            if current.version == declaration.version
                && current.sha256.eq_ignore_ascii_case(&declaration.sha256)
            {
                current.url = declaration.url;
                current.auto = declaration.auto;
                self.advance_launcher(api);
                return;
            }
        }
        // 摘要只证明「是不是同一份」，不证明「是不是更新的」：盘上这份自报的版本号
        // 是唯一的本地依据，它比下发的更新才换；没有记录时不判，放行这一次。
        if let Some(current) = self.launcher.installed_version.as_deref() {
            if !version::is_newer(&info.version, current) {
                self.logf(
                    "app",
                    &mesh_text::format(
                        mesh_text::id::ENGINE_LOG_LAUNCHER_NOT_NEWER,
                        &[&info.version, &current],
                    ),
                );
                // 盘上那份不旧：旧声明与工件都不再作数，免得拿它覆盖更新的版本。
                self.launcher.discard_artifact();
                self.launcher.declaration = None;
                self.launcher.grant = Grant::None;
                return;
            }
        }
        // 新一份：旧声明的工件与授权一起作废，然后按策略推进。
        self.launcher.discard_artifact();
        self.launcher.grant = Grant::None;
        let manual = !declaration.auto;
        let version = declaration.version.clone();
        self.launcher.declaration = Some(declaration);
        if manual {
            // 设备级策略是手动时不自动替换：只记下这一份，等用户在面板上点更新。
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_LAUNCHER_MANUAL, &[&version]),
            );
        }
        self.advance_launcher(api);
    }

    /// 推进启动器：先按声明与策略确定授权，再下载并提交。
    ///
    /// 后台任务只下载与校验；提交由这里按当下的声明与授权决定，撤回或策略变化
    /// 因此立刻生效。
    fn advance_launcher(&mut self, api: &Arc<remote::Client>) -> bool {
        let (auto, version, sha256) = match self.launcher.declaration.as_ref() {
            Some(declaration) => (
                declaration.auto,
                declaration.version.clone(),
                declaration.sha256.clone(),
            ),
            None => return false,
        };
        // 盘上已经是这一份：声明收尾，不再持有工件与授权。
        if self.launcher.installed(&sha256) {
            self.launcher.declaration = None;
            self.launcher.grant = Grant::None;
            self.launcher.discard_artifact();
            return true;
        }
        // 自动授权：每份声明记一次；传输失败后授权留着，下一拍心跳接着试。
        if self.launcher.grant == Grant::None && auto {
            self.launcher.grant = Grant::Auto;
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_AUTO_APPLY, &[&version]),
            );
        }
        // 策略关掉之后自动授权失效：不能再提交，只等用户点更新。
        if self.launcher.grant == Grant::Auto && !auto {
            self.launcher.grant = Grant::None;
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_LAUNCHER_MANUAL, &[&version]),
            );
        }
        if self.launcher.grant == Grant::None || self.launcher.task.is_some() {
            return false;
        }
        match self.launcher.artifact.clone() {
            // 上一拍的传输失败不是结论：再起一个任务，已校验的暂存件会被复用。
            Artifact::None
            | Artifact::Failed {
                kind: FailureKind::Transport,
                ..
            } => {
                self.start_launcher_download(api);
                false
            }
            Artifact::Staged(part) => self.commit_launcher(&part),
            // 内容不符是本份的结论：等新声明或用户手动重试。
            Artifact::Failed { .. } | Artifact::Committed { .. } => false,
        }
    }

    /// 起一个后台任务：只下载并校验，结果走 `Cmd::Launcher`。
    fn start_launcher_download(&mut self, api: &Arc<remote::Client>) {
        let (version, url, sha256) = match self.launcher.declaration.as_ref() {
            Some(declaration) => (
                declaration.version.clone(),
                declaration.url.clone(),
                declaration.sha256.clone(),
            ),
            None => return,
        };
        let dir = self.config.data.join(UPDATE_DIR);
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_LAUNCHER_UPDATE_FAILED, &[&err]),
            );
            return;
        }
        self.next_task = self.next_task.wrapping_add(1);
        let task = DownloadTask {
            gen: self.next_task,
            version: version.clone(),
            sha256,
        };
        self.launcher.task = Some(task.clone());
        self.logf(
            "app",
            &mesh_text::format(mesh_text::id::ENGINE_LOG_LAUNCHER_DOWNLOAD, &[&version]),
        );
        let api = Arc::clone(api);
        let data = self.config.data.clone();
        let log = Arc::clone(&self.log);
        let tx = self.self_tx.clone();
        let sent = task.clone();
        let spawned = thread::Builder::new()
            .name("mesh-launcher-update".to_string())
            .spawn(move || {
                let result = download_launcher(&api, &data, &url, &sent, &log);
                let _ = tx.send(Cmd::Launcher { task: sent, result });
            });
        if spawned.is_err() {
            self.launcher.task = None;
            self.logf(
                "app",
                mesh_text::get(mesh_text::id::ENGINE_LOG_LAUNCHER_THREAD_FAILED),
            );
        }
    }

    /// 持安装锁把已验的暂存件换成安装根里的启动器。
    ///
    /// 授权成立与工件验证过由调用方判完；这里只做短提交，拿不到锁不算结论——
    /// 工件留着，下一拍心跳再来。
    ///
    /// 顺序本身就是安全边界：先把工件落到安装目标侧的暂存对象（与目标同卷）上，
    /// 在持锁状态下对**这个对象**验摘要、类型与执行权限，全部通过才原子改名覆盖
    /// 正式路径，成功之后才更新盘上的版本与摘要事实。任何一步失败都只动暂存名，
    /// 旧启动器与旧事实原样保留——正式路径上永远只可能是上一个已认证的版本，或者
    /// 这一份已认证的新版本。
    fn commit_launcher(&mut self, part: &Path) -> bool {
        let Some(declaration) = self.launcher.declaration.clone() else {
            return false;
        };
        // 锁必须活到提交结束：暂存、校验、提升与事实更新都在持锁状态下完成。
        let _owner = match acquire_install_root(&self.config.root) {
            Ok(owner) => owner,
            Err(err) => {
                self.logf(
                    "app",
                    &mesh_text::format(mesh_text::id::ENGINE_LOG_LAUNCHER_UPDATE_FAILED, &[&err]),
                );
                return false;
            }
        };
        let dst = self
            .config
            .root
            .join(mesh_install::platform::launcher_name());
        // 提交边界上再证明一次字节：暂存件在可写的数据根里等这把锁，而「验过」只
        // 属于下载那一刻。安装锁串行化的是安装根，保不住暂存区，也不能凭一个旧
        // 下载结果留下的路径就认定「这是发布方那一份」。
        if !artifact::matches(part, &declaration.sha256) {
            let error =
                mesh_text::get(mesh_text::id::ENGINE_LOG_LAUNCHER_DIGEST_MISMATCH).to_string();
            self.logf("app", &error);
            self.launcher.artifact = Artifact::Failed {
                error,
                kind: FailureKind::Content,
            };
            return false;
        }
        match stage_launcher(part, &dst, &declaration.sha256) {
            Ok(()) => {
                // 成功之后暂存件不再有用：删掉它，下一份声明重新下。
                let _ = std::fs::remove_file(part);
                self.logf(
                    "app",
                    &mesh_text::format(
                        mesh_text::id::ENGINE_LOG_LAUNCHER_UPDATED,
                        &[&declaration.version],
                    ),
                );
                // 落地成功之后盘上的事实才跟着换：同一进程内后续发布按它做单调判断。
                self.launcher.installed_sum = declaration.sha256;
                self.launcher.installed_version = Some(declaration.version);
                self.launcher.declaration = None;
                self.launcher.grant = Grant::None;
                self.launcher.artifact = Artifact::None;
                true
            }
            // 已验工件留在暂存区，下一拍再试；盘上那份没动，事实也不变。
            Err(StageError::Retry(reason)) => {
                self.logf(
                    "app",
                    &mesh_text::format(
                        mesh_text::id::ENGINE_LOG_LAUNCHER_REPLACE_FAILED,
                        &[&reason],
                    ),
                );
                false
            }
            // 这份字节在这台机器上换不上去：不再自动重试。
            Err(StageError::Rejected(reason)) => {
                self.logf("app", &reason);
                self.launcher.artifact = Artifact::Failed {
                    error: reason,
                    kind: FailureKind::Content,
                };
                false
            }
        }
    }

    /// 用户点了更新：给当前启动器声明一次手动授权，返回这一次是否真的换了。
    ///
    /// 手动授权留到替换成功或声明变化为止：提交失败时它还在，用户可以再点一次。
    /// 返回值只服务于「一次点击的结论」：换掉了就不该再按「没有可装的」回答。
    pub(crate) fn apply_pending_launcher(&mut self) -> bool {
        if self.launcher.declaration.is_none() {
            return false;
        }
        // 用户明确要求再来一轮：本份的终止性失败作废。
        if matches!(self.launcher.artifact, Artifact::Failed { .. }) {
            self.launcher.artifact = Artifact::None;
        }
        self.launcher.grant = Grant::Manual;
        match self.control.api() {
            Some(api) => self.advance_launcher(&api),
            None => false,
        }
    }

    /// 下载任务的结果：只把工件放进暂存状态，提交交给下一拍 [`Engine::advance_update`]。
    ///
    /// 任务不是当前声明的那一个（撤回、换了一份、重复回报）时，结果只清掉自己的
    /// 临时文件，不许把旧内容变成「可以安装」。
    pub(crate) fn on_launcher_result(&mut self, task: DownloadTask, result: LauncherResult) {
        if self.launcher.task.as_ref() != Some(&task) {
            if let LauncherResult::Staged { path } = result {
                let _ = std::fs::remove_file(path);
            }
            return;
        }
        self.launcher.task = None;
        let current = self.launcher.accepts(&task);
        match result {
            LauncherResult::Staged { path } if current => {
                self.launcher.artifact = Artifact::Staged(path);
            }
            LauncherResult::Staged { path } => {
                // 任务跑完时声明已经撤回或换了：这份内容不再被授权。
                let _ = std::fs::remove_file(path);
            }
            LauncherResult::Failed { kind, error } if current => {
                self.launcher.artifact = Artifact::Failed { error, kind };
            }
            LauncherResult::Failed { .. } => {}
        }
    }

    /// 清掉 `update/` 里上一轮留下的临时文件。
    ///
    /// 只清这个目录：`update.tar.zst` 在数据根下，它是「请安装」的信号，不是临时
    /// 文件，任何时候都不该由客户端顺手删掉。
    pub(crate) fn clean_update_dir(&mut self) {
        let dir = self.config.data.join(UPDATE_DIR);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => return,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // 这一层既放过半截下载（文件）也放过临时目录，两种都要清得掉。
            let outcome = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            match outcome {
                Ok(()) => self.logf(
                    "app",
                    &mesh_text::format(mesh_text::id::ENGINE_LOG_CLEAN_TEMP_FILE, &[&name]),
                ),
                Err(err) => self.logf(
                    "app",
                    &mesh_text::format(mesh_text::id::ENGINE_LOG_CLEAN_TEMP_FILE_FAILED, &[&err]),
                ),
            }
        }
    }

    /// 安装根的写权；拿不到就是“这一轮先不提交”，由调用方保留暂存件。
    fn own_install_root(&mut self) -> Option<mesh_install::lock::Lock> {
        // 锁在安装根下：它标定的是「谁能写这一份 A/B 安装」，与数据根无关。
        match acquire_install_root(&self.config.root) {
            Ok(owner) => Some(owner),
            Err(err) => {
                self.logf("app", &err);
                None
            }
        }
    }
}

/// 交接给启动器的命令行：包、旧进程号，以及客户端验过的那份整包摘要。
///
/// 摘要就是发布签名盖住的那个值：客户端已经验过签名，启动器只需要再证明一遍
/// 「盘上的字节没换过」。
pub(crate) fn handoff_command(
    launcher: &Path,
    path: &Path,
    sha256: &str,
    data: &Path,
) -> std::process::Command {
    let mut command = std::process::Command::new(launcher);
    // 数据根一起交接：启动器装完之后要按同一个数据根拉起客户端，否则这次的包、
    // 摘要与下一次运行的身份会落在两个目录里。
    command
        .arg("--file")
        .arg(path)
        .arg("--wait-for")
        .arg(std::process::id().to_string())
        .arg("--sha256")
        .arg(sha256)
        .arg("--data-root")
        .arg(data);
    command
}

/// 下载并校验更新包，落成 `<root>/update.tar.zst.part`。
///
/// 返回的是暂存文件，**不是**固定路径：改名由引擎在确认这次交接确实被授权之后
/// 做（[`commit_package`]）。半截文件、被撤回的声明、被换掉的旧任务都不会在
/// 安装根下留下一个「请安装」的信号。
pub(crate) fn download_package(
    api: &remote::Client,
    root: &Path,
    url: &str,
    want: &str,
) -> Result<PathBuf, DownloadError> {
    let part = root.join(format!("{}.part", layout::UPDATE_FILE));
    let _ = std::fs::remove_file(&part);
    // 字节没到手：连接、超时、半路断、HTTP 错，都归传输。读半截文件也归这里——
    // 那是本机磁盘的事，不说明这份包是坏的。
    if let Err(err) = api.download(url, &part, MAX_UPDATE_BYTES, DOWNLOAD_TIMEOUT) {
        let _ = std::fs::remove_file(&part);
        return Err(DownloadError::transport(err.to_string()));
    }
    let Some(sum) = artifact::digest_file(&part) else {
        let _ = std::fs::remove_file(&part);
        return Err(DownloadError::transport(
            mesh_text::get(mesh_text::id::ENGINE_TEXT_READ_DOWNLOAD_FAILED).to_string(),
        ));
    };
    // 服务端没给摘要就不装：摘要为空时放行等于给「中间人换包」留了唯一一道缝。
    if want.is_empty() {
        let _ = std::fs::remove_file(&part);
        return Err(DownloadError::content(
            mesh_text::get(mesh_text::id::ENGINE_TEXT_NO_DIGEST_REFUSE).to_string(),
        ));
    }
    // 字节到手但对不上：再下一百遍还是这一份，归内容。
    if !sum.eq_ignore_ascii_case(want) {
        let _ = std::fs::remove_file(&part);
        return Err(DownloadError::content(mesh_text::format(
            mesh_text::id::ENGINE_TEXT_DIGEST_MISMATCH,
            &[&sum],
        )));
    }
    Ok(part)
}

/// 安装根的写权：数据根下的 `install.lock`，启动器 `Owner` 用的同一把。
///
/// 放在数据根而不是安装根：启动器在 `%ProgramFiles%` 下以普通权限运行，那里写不了锁；
/// 而两边都要互斥在「谁在改安装根」上，所以只能落在都写得动的地方。
fn acquire_install_root(root: &Path) -> Result<mesh_install::lock::Lock, String> {
    mesh_install::lock::acquire(&mesh_install::lock::Lock::owner_path(root)).map_err(
        |err| match err {
            mesh_install::Error::AlreadyRunning => {
                mesh_text::get(mesh_text::id::LAUNCHER_ERROR_INSTALL_ROOT_BUSY).to_string()
            }
            err => err.to_string(),
        },
    )
}

/// 安装目标侧的暂存名：与 `dst` 同目录的固定后缀文件。
///
/// 暂存件在数据根、目标是安装根：两者常常不在同一个卷上（`%LOCALAPPDATA%` 在 C:，
/// 程序装在 D: 或 S:）。所以先把工件复制到目标旁边的这个固定名上——从这一刻起它
/// 与目标同卷，改名才是原子的，也不会出现半个启动器。
fn launcher_staging(dst: &Path) -> PathBuf {
    let mut name = dst.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    dst.with_file_name(name)
}

/// 目标侧暂存失败的两类结局：下一拍还能再试的 IO 失败，与「这份字节换不上去」。
#[derive(Debug)]
pub(crate) enum StageError {
    Retry(String),
    Rejected(String),
}

/// 把已验工件放到安装目标侧、校验暂存对象，再原子提升覆盖 `dst`。
///
/// 校验的对象就是即将被改名的那一个文件：摘要、类型与（Unix 的）可执行位都在
/// 改名之前判完。任何一步失败都只动暂存名，`dst` 仍是旧字节。
pub(crate) fn stage_launcher(part: &Path, dst: &Path, want: &str) -> Result<(), StageError> {
    let staged = launcher_staging(dst);
    // 上一次中断可能留下这个固定名：先清掉，复制不能与旧残片合并，也不能顺着一个
    // 预先放好的链接写到别处去。
    match std::fs::remove_file(&staged) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(StageError::Retry(format!(
                "清理 {} 失败：{err}",
                staged.display()
            )))
        }
    }
    std::fs::copy(part, &staged)
        .map_err(|err| StageError::Retry(format!("复制到 {} 失败：{err}", staged.display())))?;
    let outcome = verify_staged(&staged, want);
    match outcome {
        Ok(()) => std::fs::rename(&staged, dst).map_err(|err| {
            let _ = std::fs::remove_file(&staged);
            StageError::Retry(format!("改名到 {} 失败：{err}", dst.display()))
        }),
        Err(err) => {
            let _ = std::fs::remove_file(&staged);
            Err(err)
        }
    }
}

/// 校验目标侧暂存对象：普通文件、摘要与声明一致、可以执行。
///
/// Windows 上没有可执行位：新文件继承安装根的 DACL，权限由安装根本身保证。
fn verify_staged(path: &Path, want: &str) -> Result<(), StageError> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|err| StageError::Retry(format!("读 {} 失败：{err}", path.display())))?;
    if !meta.is_file() {
        return Err(StageError::Rejected(format!(
            "启动器暂存对象 {} 不是普通文件",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|err| {
            StageError::Rejected(format!("设置 {} 的可执行位失败：{err}", path.display()))
        })?;
        let mode = std::fs::metadata(path)
            .map_err(|err| StageError::Retry(format!("读 {} 失败：{err}", path.display())))?
            .permissions()
            .mode();
        if mode & 0o111 == 0 {
            return Err(StageError::Rejected(format!(
                "启动器暂存对象 {} 没有可执行位",
                path.display()
            )));
        }
    }
    if !artifact::matches(path, want) {
        return Err(StageError::Rejected(
            mesh_text::get(mesh_text::id::ENGINE_LOG_LAUNCHER_DIGEST_MISMATCH).to_string(),
        ));
    }
    Ok(())
}

/// 提交结果：包已经在固定名上。`reused` 为真表示没有下载也没有改名——固定名上
/// 那一份本来就是这一份。
pub(crate) struct Committed {
    pub path: PathBuf,
    pub reused: bool,
}

/// 把校验过的暂存文件连同它的整包摘要放到固定名：从这一刻起它才是「请安装」的信号。
///
/// Unix 上摘要先落盘、包后改名：包名本身就是信号，常驻启动器可能在这一瞬间已经
/// 读走它——摘要晚到一次，那一份就只能按手动路径只验清单。Windows 的摘要走交接
/// 命令行，这里不落文件。
///
/// 固定名上可能还留着一份没被消费的包：上一次交接没被接收、进程随后重启，那份包
/// 就再没人认领。同一份（摘要相同）直接复用，省掉一次整包下载；不是同一份就删掉
/// 再改名——Windows 上目标被占用或只读时改名才会失败，删掉能把这条路让开。
///
/// 调用方必须持有安装根写权。
pub(crate) fn commit_package(part: &Path, root: &Path, sha256: &str) -> Result<Committed, String> {
    #[cfg(unix)]
    let sum = {
        let sum = root.join(layout::UPDATE_DIGEST);
        mesh_install::atomic_replace(&sum, sha256.as_bytes(), 0o644)
            .map_err(|err| mesh_text::format(mesh_text::id::ENGINE_TEXT_PERSIST_FAILED, &[&err]))?;
        sum
    };
    #[cfg(not(unix))]
    let _ = sha256;
    let dst = root.join(layout::UPDATE_FILE);
    if dst.exists() {
        if artifact::matches(&dst, sha256) {
            // 盘上那份就是这一份：暂存件没有用处了，固定名不动。
            let _ = std::fs::remove_file(part);
            return Ok(Committed {
                path: dst,
                reused: true,
            });
        }
        // 不是同一份：留着它，下一次交接就会装一个已经不再被授权的版本。
        if let Err(err) = std::fs::remove_file(&dst) {
            #[cfg(unix)]
            let _ = std::fs::remove_file(&sum);
            return Err(mesh_text::format(
                mesh_text::id::ENGINE_TEXT_PERSIST_FAILED,
                &[&err],
            ));
        }
    }
    if let Err(err) = std::fs::rename(part, &dst) {
        // 包没成信号，摘要也不再属于任何一份：一起撤掉，别留下孤立的授权。
        #[cfg(unix)]
        let _ = std::fs::remove_file(&sum);
        return Err(mesh_text::format(
            mesh_text::id::ENGINE_TEXT_PERSIST_FAILED,
            &[&err],
        ));
    }
    Ok(Committed {
        path: dst,
        reused: false,
    })
}

/// 后台下载启动器：只下载与校验，提交留给引擎。
///
/// 暂存件固定叫 `launcher.new`，属于产生它的那个任务：校验通过就交给引擎，
/// 失败按「字节有没有到手」分类——传输失败下一拍重试，摘要不符是本份的结论。
fn download_launcher(
    api: &remote::Client,
    data: &Path,
    url: &str,
    task: &DownloadTask,
    log: &Log,
) -> LauncherResult {
    let temp = data.join(UPDATE_DIR).join(LAUNCHER_ARTIFACT);
    // 上一轮已经下好并校验过、只是还没提交的那一份：直接复用，不重下。
    if !artifact::matches(&temp, &task.sha256) {
        let _ = std::fs::remove_file(&temp);
        if let Err(err) = api.download(url, &temp, MAX_UPDATE_BYTES, LAUNCHER_TIMEOUT) {
            log.add(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_LAUNCHER_DOWNLOAD_FAILED, &[&err]),
            );
            // 传输失败不是结论：下一轮心跳再试。判成失败会让这一份在进程余下的
            // 生命周期里再也不重试，一次网络抖动就永久停在一个旧启动器上。
            return LauncherResult::Failed {
                kind: FailureKind::Transport,
                error: err.to_string(),
            };
        }
        if !artifact::matches(&temp, &task.sha256) {
            log.add(
                "app",
                mesh_text::get(mesh_text::id::ENGINE_LOG_LAUNCHER_DIGEST_MISMATCH),
            );
            let _ = std::fs::remove_file(&temp);
            return LauncherResult::Failed {
                kind: FailureKind::Content,
                error: String::new(),
            };
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755)) {
            log.add(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_LAUNCHER_CHMOD_FAILED, &[&err]),
            );
            let _ = std::fs::remove_file(&temp);
            return LauncherResult::Failed {
                kind: FailureKind::Content,
                error: err.to_string(),
            };
        }
    }
    LauncherResult::Staged { path: temp }
}
