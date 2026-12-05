//! 引擎线程：一个事件循环，控制面与 core 各按自己的期限推进。
//!
//! 只有这个线程读写 [`Engine`] 里的状态。别的线程（心跳、下载、面板、STUN）只能通过
//! [`Cmd`] 投递结果、通过 [`StateCell`] 读快照。
//!
//! 循环只有一个：每次唤醒取「下一次联系控制面」与「下一次重拉 core」里最早的那个，
//! 到点各推进各的。控制面不可达只会让心跳退避，不会让 core 的监督停下来。

use crate::autostart;
use crate::clock;
use crate::control::Control;
use crate::identity::{AuthMode, Identity, Loaded};
use crate::log::Log;
use crate::services;
use crate::startup::{StartupBlocked, StartupInput};
use crate::views::{Fault, Observation, Published, Snapshot, StateCell};
use crate::{coreline, startup, sync, update, Reply, Shutdown};
use mesh_install::layout;
use mesh_remote as remote;
use mesh_state::hints::parse_hints;
use mesh_state::{ClientConfig, Store};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub use crate::settings::SettingsInput;

/// 单次心跳的 HTTP 超时（Go 是 20s）。
pub(crate) const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(20);
/// core 活过这么久才算“这次启动成功”，否则继续放大重拉退避。
///
/// 一分钟而不是几秒：崩溃循环里的 core 往往能就绪、再在半分钟到一分钟内倒掉
/// （网卡创建失败约 15 秒）。判据太短等于每次崩溃都算成功，退避永远回到第一档。
pub(crate) const CORE_HEALTHY_LIFETIME: Duration = Duration::from_secs(60);
/// 两次重拉之间固定的间隔。
///
/// 不做指数退避：这类故障（网卡建不出来、旧实例停不掉）能不能好取决于下一次尝试，
/// 退避只把两次尝试越拉越开，反而错过自愈的那一次。
pub(crate) const REVIVE_INTERVAL: Duration = Duration::from_secs(30);
/// 一轮自动重拉的次数上限。10 次配 30 秒间隔，一轮约五分钟。
pub(crate) const MAX_REVIVE_ATTEMPTS: u32 = 10;
/// 一轮用完挂起多久再开始下一轮。
///
/// 实测 Windows 的 wintun 设备从 PnP 的 Error 态恢复要七分钟以上，比一轮长得多；
/// 挂起期间不刷日志，到点自动再来一轮，不需要人守着。
pub(crate) const REVIVE_COOLDOWN: Duration = Duration::from_secs(10 * 60);
/// 等 core 停止回复的上限。core 内部另有 5s 软停 + 3s 强杀的预算。
const STOP_REPLY_TIMEOUT: Duration = Duration::from_secs(15);
/// STUN 结果的刷新间隔。
pub(crate) const STUN_REFRESH_INTERVAL: Duration = Duration::from_secs(20);
/// 本地身份读不出来时的重试间隔。
const LOCAL_STATE_RETRY: Duration = Duration::from_secs(5);

/// 面向界面的连接状态。只由 `Engine::status` 从两个生命周期推导，处理器不直接写它。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Unconfigured,
    Connecting,
    Online,
    Degraded,
    Error,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Unconfigured => "unconfigured",
            Status::Connecting => "connecting",
            Status::Online => "online",
            Status::Degraded => "degraded",
            Status::Error => "error",
        }
    }
}

/// 引擎的入队点。后台路径只是“把结果交回来”，所有判断都在引擎线程里做。
#[allow(clippy::large_enum_variant)] // 心跳结果与探测结果都带正文，搬进 Box 只是多一次分配
                                     // ：引擎每轮只处理少量消息。
pub enum Cmd {
    /// 心跳线程只负责取样与发请求；响应处理在引擎里，首次与周期走同一段。
    Heartbeat {
        /// 发这条结果的心跳代次。重连/换身份之后的旧结果由引擎丢掉。
        gen: u64,
        /// 这一轮的运行时观测：心跳线程查了 core 的 `ListPeer` 与路由表。
        /// `None` 表示查不到（core 没起或 RPC 超时）——那是「不知道」，不是「不通」。
        reachable: Option<bool>,
        result: Result<remote::Heartbeat, remote::Error>,
    },
    Core(mesh_core::Event),
    /// 一轮服务探测的结果。身份代次、轮次 id 与清单 hash 一起把结果绑定到发出它的
    /// 那次探测：换过身份或清单、或者轮次更早，结果都不认。
    Probed(services::Probed),
    /// STUN 刷新结果。带 core 代次：查询期间换了 core，这份结果就不属于现在这个实例。
    Stun {
        gen: u64,
        info: mesh_etrpc::StunInfo,
    },
    /// 一份下载任务的完成消息。带着任务代次：撤回、同版本重发与换任务之后，
    /// 旧任务的结果不许消费新状态。
    Download {
        task: update::DownloadTask,
        /// 失败带着分类：传输失败会一直重试，内容失败计数到上限就停。
        result: Result<PathBuf, update::DownloadError>,
    },
    /// 启动器替换的结果。锁被占是“没结论”，不是失败。
    Launcher {
        task: update::DownloadTask,
        result: update::LauncherResult,
    },
    Settings(SettingsInput, Reply<Result<Snapshot, String>>),
    Reset(Reply<Result<Snapshot, String>>),
    /// 重新读一次系统里的开机自启状态。打开面板时用：它要的是「此刻的真相」，
    /// 不跟心跳节拍走。
    RefreshAutostart(Reply<bool>),
    ApplyUpdate(Reply<Result<(), String>>),
    Reconnect,
}

/// 用户动作失败（保存设置、应用更新）由 client 弹一次框。
pub enum Notice {
    ActionFailed(String),
}

/// 引擎配置。版本号由 `build.rs` 注入后传进来，不从磁盘读。
pub struct Config {
    /// 安装根：可执行文件与槽目录。可以只读。
    pub root: PathBuf,
    /// 数据根：`config/`、`log/`、待装包与安装记录。必须可写。
    pub data: PathBuf,
    /// 主程序所在目录。`easytier-core` 必须与它同层，所以这里给的是「同层」的
    /// 具体路径，而不是让引擎去拼 `bin`：测试与直接运行主程序的场景各有各的布局。
    pub program_dir: PathBuf,
    pub self_version: String,
    /// 本机主机名：配置里没写设备名时用它。
    pub hostname: String,
    /// `--disable-auto-update`：本地一票否决服务端的包级开关。
    pub auto_update_disabled: bool,
}

/// 一代 core 的期望输入。
///
/// 期望规格与运行实例实际应用的规格相等就不换进程，不等就换：配置同步、改名、
/// 凭据轮换与重新绑定都走这一条判据，不再各写一套“要不要重启”。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CoreSpec {
    /// 身份代次：控制面地址。换了地址就是另一个控制面下发的配置。
    pub generation: String,
    /// 磁盘上 `config.toml` 的摘要（16 位十六进制）。
    pub config_hash: String,
    /// 实际传给 `--hostname` 的名字。
    pub hostname: String,
    /// 身份二选一；凭据节点带着 core 实际加载的那张 id。
    pub auth: AuthMode,
}

/// 一次 core 代管。`gen` 是引擎分配的代号，事件按它归并；`spec` 是它实际应用的
/// 规格；`pid` 为零表示还没就绪（`Started` 之后才有进程号）。
pub(crate) struct CoreRun {
    pub gen: u64,
    pub pid: u32,
    pub spec: CoreSpec,
    pub rpc_addr: SocketAddr,
    /// 就绪时刻（unix 秒），给快照用。
    pub started_unix: i64,
}

/// core 的恢复计划：自动重拉的档位与期限的唯一来源。
///
/// 进程实例在 [`CoreRun`] 里，这里只回答「下一次自动重拉在什么时候」。旧实例
/// 尚未确认退出而重试已经排上是合法组合，两者不能压成同一个互斥状态。
#[derive(Default)]
pub(crate) struct Recovery {
    pub(crate) plan: RecoveryPlan,
    /// 这一轮要收敛到的输入。同一份输入的再次尝试按计划走；换了输入就是新意图，
    /// 整份计划作废。
    pub(crate) input: Option<CoreSpec>,
    /// 连续失败次数：只由本计划的转换更新。
    pub(crate) attempt: u32,
    /// 最近一次确认就绪的时刻：判断上一代是不是「刚起来就死」，判读一次即消费。
    pub(crate) last_ready: Option<Instant>,
}

/// 恢复计划的三态。`next_deadline` 只从这里的期限取值。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecoveryPlan {
    /// 没有排期：下一次收敛可以立即启动。
    #[default]
    Idle,
    /// 到点再试一次。
    RetryAt(Instant),
    /// 一轮次数用完，挂起到期后自动再开一轮。
    CooldownUntil(Instant),
}

impl Recovery {
    /// 登记本次要收敛到的输入。换了输入就是新的开始：计数与排期一起作废。
    pub(crate) fn observe(&mut self, input: Option<&CoreSpec>) {
        if self.input.as_ref() != input {
            self.reset();
            self.input = input.cloned();
        }
    }

    /// 清空排期、档位与就绪时刻：换身份、手工重连走这一条。
    pub(crate) fn reset(&mut self) {
        *self = Recovery::default();
    }

    /// 收敛成功：排期用掉。档位与就绪时刻留着，下一代失败时还要用。
    pub(crate) fn converged(&mut self) {
        self.plan = RecoveryPlan::Idle;
    }

    /// core 就绪：排期清空，记住这一代的就绪时刻。
    pub(crate) fn ready(&mut self, now: Instant) {
        self.plan = RecoveryPlan::Idle;
        self.last_ready = Some(now);
    }

    /// 一次失败：推进档位并排下一次尝试；一轮用完转挂起。
    ///
    /// 上一代活够 `CORE_HEALTHY_LIFETIME` 才算这次启动成功，档位回到第一档；
    /// 就绪时刻在这里被消费，同一代只回答一次「它活得够不够久」。
    pub(crate) fn fail(&mut self, now: Instant) {
        let healthy = self
            .last_ready
            .take()
            .is_some_and(|at| now.saturating_duration_since(at) >= CORE_HEALTHY_LIFETIME);
        if healthy {
            self.attempt = 0;
        }
        if self.attempt >= MAX_REVIVE_ATTEMPTS {
            self.plan = RecoveryPlan::CooldownUntil(now + REVIVE_COOLDOWN);
        } else {
            self.attempt += 1;
            self.plan = RecoveryPlan::RetryAt(now + REVIVE_INTERVAL);
        }
    }

    /// 立刻再试一次：手工重连与挂起到期都是「一轮从头开始」。
    pub(crate) fn retry_now(&mut self, now: Instant) {
        self.reset();
        self.plan = RecoveryPlan::RetryAt(now);
    }

    /// 现在能不能自动启动：没有排期，或重试已经到点。挂起只能由到点结束。
    fn allows(&self, now: Instant) -> bool {
        match self.plan {
            RecoveryPlan::Idle => true,
            RecoveryPlan::RetryAt(at) => at <= now,
            RecoveryPlan::CooldownUntil(_) => false,
        }
    }

    /// 下一次自动推进的时刻；没有排期时为空。
    pub(crate) fn due(&self) -> Option<Instant> {
        match self.plan {
            RecoveryPlan::Idle => None,
            RecoveryPlan::RetryAt(at) | RecoveryPlan::CooldownUntil(at) => Some(at),
        }
    }

    /// 挂起中：停止自动重拉。
    pub(crate) fn halted(&self) -> bool {
        matches!(self.plan, RecoveryPlan::CooldownUntil(_))
    }
}

/// 一次收敛失败的两类。
///
/// 输入不成立时根本没有尝试启动（配置读不出、没有凭据），不该烧重试次数、也不该
/// 被说成「连续启动失败」；只有真的试过启动或停止，才按恢复计划再排一次。
#[derive(Debug)]
pub(crate) enum CoreFailure {
    /// 期望输入不成立：等输入变，不动恢复计划。
    Input(String),
    /// 启动或停止 core 失败：按恢复计划再试。
    Attempt(String),
}

impl CoreFailure {
    pub(crate) fn message(&self) -> &str {
        match self {
            CoreFailure::Input(message) | CoreFailure::Attempt(message) => message,
        }
    }
}

pub(crate) struct Engine {
    pub(crate) config: Config,
    pub(crate) store: Store,
    pub(crate) cell: Arc<StateCell>,
    pub(crate) notices: Sender<Notice>,
    pub(crate) shutdown: Arc<Shutdown>,
    pub(crate) log: Arc<Log>,
    /// 日志打不开时的原因：快照的 lastError 会带上它（与 Go 的 logErr 一致）。
    pub(crate) log_error: String,

    pub(crate) inbox: Receiver<Cmd>,
    pub(crate) self_tx: Sender<Cmd>,
    pub(crate) core_tx: Sender<mesh_core::Cmd>,

    /// 与控制面的绑定、代次、在途状态与退避。
    pub(crate) control: Control,
    /// 本机身份与配置。
    pub(crate) identity: Identity,
    /// 本代 core 与最近一次心跳观测到的本机事实。
    pub(crate) observation: Observation,
    /// 服务清单与本机探测：清单来自心跳，结果只给面板读。
    pub(crate) services: services::State,
    /// 界面上那句错误行。
    pub(crate) fault: Fault,
    /// 开机自启此刻的事实。
    pub(crate) autostart: autostart::State,

    pub(crate) core: Option<CoreRun>,
    /// core 的恢复计划：重试档位与下一次期限的唯一来源。
    pub(crate) recovery: Recovery,
    pub(crate) next_gen: u64,
    /// core 输出的最后一行（错误行优先），停手时的 fault 文案用它说清真正的原因。
    pub(crate) core_tail: Arc<coreline::CoreTail>,

    pub(crate) update: update::UpdateState,
    /// 下载任务的代次，只增不减：换声明会重置其状态，代次不能跟着重置，
    /// 否则旧任务的完成消息会认领新任务。
    pub(crate) next_task: u64,
    /// 启动器槽位的本地状态。与 `update` 分开：那份会随客户端包声明重建。
    pub(crate) launcher: update::LauncherState,
    /// 验发布签名用的公钥（hex）。生产就是编进 remote 的那一把，测试换成自己
    /// 生成的密钥对——发布私钥不在这台机器上，只有这样才能测到接受路径。
    pub(crate) release_key: String,
    pub(crate) core_path_used: String,
    /// STUN 刷新线程的停止通道：整条引擎线程一个，不再随重连新建。
    pub(crate) stun_stop: Option<Sender<()>>,
}

/// `spawn` 的返回值：命令入口、引擎线程句柄，以及面板要读的日志句柄。
pub type EngineHandle = (Sender<Cmd>, JoinHandle<()>, Arc<Log>);

/// 起引擎线程，返回它的命令入口、线程句柄与日志句柄。
///
/// 与 MODULES.md 的签名差异：引擎要给自己投递心跳结果与 core 事件，必须持有
/// `Sender<Cmd>`，所以这里自己建 channel 并把发送端交出去（调用方只拿 Sender）。
///
/// 同步注册一步收尾：`Shutdown::run_and_exit` 时先停 core。
///
/// 安全 Store 只在这里打开一次：配置目录初始化、启动输入（读已有配置、合并命令行
/// 覆盖项、落盘）与安装目录检查都在起网络与 core 之前完成。任何一步失败都返回
/// [`StartupBlocked`]：ERROR 日志已写入，此时没有拉起任何线程，调用方负责让进程
/// 以非零退出码结束。
pub fn spawn(
    config: Config,
    input: StartupInput,
    cell: Arc<StateCell>,
    notices: Sender<Notice>,
    shutdown: Arc<Shutdown>,
) -> Result<EngineHandle, StartupBlocked> {
    let (tx, inbox) = channel();
    let log_path = config.data.join(layout::LOG).join("client.log");
    let (log, log_error) = match Log::open(&log_path) {
        Ok(log) => (log, String::new()),
        Err(err) => (
            Log::unavailable(&log_path),
            mesh_text::format(mesh_text::id::ENGINE_TEXT_LOG_UNAVAILABLE, &[&err]),
        ),
    };
    // 面板也读这份日志（内存队列），所以在引擎线程拿走之前留一个句柄。
    let log = Arc::new(log);
    let log_for_panel = Arc::clone(&log);
    // 打开状态目录时会收紧 `config/` 的权限，失败即打不开：一份可能对其它本地账户
    // 可读的私钥不能带着跑，也不该假装能跑。日志已经建好，这里写同一种 ERROR 并
    // 终止启动，由启动器按「启动确认失败」回滚。
    let store = match Store::open(&config.data) {
        Ok(store) => store,
        Err(err) => return Err(startup::config_blocked(&log, err.to_string())),
    };
    // 安装根的权限决定谁能替换下一次以提权身份启动的可执行文件。质检不通过时
    // 闸门已经写过 ERROR 日志，这里直接终止启动，不拉起 core。
    startup::check(&config.root, &config.program_dir, &log)?;
    // 启动输入在这里一次落地：主程序不再读业务配置，也不再有第二份 Store。
    let client = startup::prepare(&store, &input, &log)?;

    // core 事件包成 Cmd::Core 投回引擎；core 输出的每一行先去掉时间戳、打码再落盘。
    //
    // 落盘之外还留一份最后一行：引擎看不到 core 的 stdout，崩溃循环停手时除了退出码
    // 就只有这一句能说清“为什么起不来”，而它必须由这里顺手带出来。
    let inbox_tx = tx.clone();
    let log_for_core = Arc::clone(&log);
    let core_tail = Arc::new(coreline::CoreTail::default());
    let tail_for_core = Arc::clone(&core_tail);
    let core_tx = mesh_core::spawn(
        move |event| {
            let _ = inbox_tx.send(Cmd::Core(event));
        },
        move |line| {
            let cleaned = coreline::clean(line);
            tail_for_core.observe(&cleaned);
            log_for_core.add("core", &cleaned);
        },
    );

    // Shutdown 里先停 core：这一步可能从引擎线程（更新交接）或 client 线程触发。
    let stop_tx = core_tx.clone();
    shutdown.register(move || {
        let (reply_tx, reply_rx) = channel();
        if stop_tx
            .send(mesh_core::Cmd::Stop { reply: reply_tx })
            .is_ok()
        {
            let _ = reply_rx.recv_timeout(STOP_REPLY_TIMEOUT);
        }
    });

    // 用户主动退出就注销开机自启：他要的是「这次退出之后别再自己起来」。更新交接、
    // 崩溃与 SIGTERM 都不是用户退出，任务必须留着，否则每次自动更新之后自启就没了。
    // 用弱引用读那个标记，免得 Shutdown 持有自己的 Arc。失败只记日志：退出路径上
    // 弹框没人看，而且下次启动会重新注册。
    if autostart::SUPPORTED {
        let flag = std::sync::Arc::downgrade(&shutdown);
        let log = std::sync::Arc::clone(&log);
        shutdown.register(move || {
            let Some(shutdown) = flag.upgrade() else {
                return;
            };
            if !shutdown.user_quit() {
                return;
            }
            match autostart::unregister() {
                Ok(()) => log.add(
                    "app",
                    mesh_text::get(mesh_text::id::ENGINE_LOG_AUTOSTART_REMOVED),
                ),
                Err(err) => log.add(
                    "app",
                    &mesh_text::format(mesh_text::id::ENGINE_LOG_AUTOSTART_REMOVE_FAILED, &[&err]),
                ),
            }
        });
    }

    // 启动器的两件事实只读一次：安装根下那份的摘要，与它自报的版本号。
    //
    // 这里读到的 `launcher.json` 描述的是「上一次被拉起的那个启动器」，本进程
    // 不重置也不重读：替换成功之后盘上那份已经是新的，事实由替换结果更新
    // （见 `Engine::on_launcher_result`），只有下一次启动才是新的在跑。
    let launcher = update::LauncherState::read(&config.root, &config.data);
    let identity = Identity::new(client, &store);
    let engine = Engine {
        store,
        cell,
        notices,
        shutdown,
        log,
        log_error,
        self_tx: tx.clone(),
        inbox,
        core_tx,
        control: Control::default(),
        identity,
        observation: Observation::default(),
        services: services::State::default(),
        fault: Fault::default(),
        autostart: autostart::State::default(),
        core: None,
        recovery: Recovery::default(),
        next_gen: 0,
        core_tail,
        update: update::UpdateState::default(),
        next_task: 0,
        launcher,
        release_key: remote::signing::RELEASE_PUBLIC_KEY.to_string(),
        core_path_used: String::new(),
        stun_stop: None,
        config,
    };
    let handle = thread::Builder::new()
        .name("mesh-engine".to_string())
        .spawn(move || engine.run())
        .expect("启动引擎线程失败");
    Ok((tx, handle, log_for_panel))
}

/// `pump` 的结果。
enum Flow {
    /// 给的时间用完了（该推进到期的那一件事）。
    Timeout,
    /// 命令端全部断开（进程要退了）。
    Closed,
}

impl Engine {
    fn run(mut self) {
        // 第一行永远写清自己在跑哪个版本：headless 上只有日志可看。
        self.logf(
            "app",
            &mesh_text::format(
                mesh_text::id::ENGINE_LOG_CLIENT_STARTED,
                &[&self.config.self_version],
            ),
        );
        self.clean_update_dir();
        self.refresh_identity();
        self.register_autostart();
        self.reload_identity();
        // 先用磁盘上那份配置把 core 拉起来，再开始心跳：控制面不可达只该让状态
        // 降级，不该把数据面一起停掉。
        self.start_core_from_disk();
        self.start_stun_loop();
        self.publish();
        loop {
            if self.shutdown.triggered() {
                break;
            }
            match self.pump() {
                Flow::Timeout => {
                    self.on_deadline();
                    self.publish();
                }
                Flow::Closed => break,
            }
        }
        self.stop_stun_loop();
        let _ = self.stop_core();
        self.publish();
        self.log.close();
    }

    /// 处理 inbox，直到某一边的期限到点或命令端断开；每条消息之后发布快照。
    ///
    /// 期限在每条命令之后重新算：命令本身可能把下一次心跳提前（设置、重连），
    /// 拿消息进来之前的期限继续等会让它白等一个周期。
    fn pump(&mut self) -> Flow {
        loop {
            // 收尾已经开始：退出只有一条路（Shutdown），引擎不必再处理任何命令。
            if self.shutdown.triggered() {
                return Flow::Closed;
            }
            let received = match self.next_deadline() {
                Some(wait) => self.inbox.recv_timeout(wait),
                None => self
                    .inbox
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            };
            match received {
                Ok(cmd) => {
                    self.handle(cmd);
                    self.publish();
                }
                Err(RecvTimeoutError::Timeout) => return Flow::Timeout,
                Err(RecvTimeoutError::Disconnected) => return Flow::Closed,
            }
        }
    }

    /// 下一次该被唤醒的时刻：控制面与 core 各自期限里最早的那个。
    ///
    /// core 的期限只从恢复计划读：重试与挂起是同一个状态的两个取值。
    pub(crate) fn next_deadline(&self) -> Option<Duration> {
        self.control
            .due()
            .into_iter()
            .chain(self.recovery.due())
            .chain(self.services.due())
            .min()
            .map(|due| due.saturating_duration_since(Instant::now()))
    }

    /// 到点了：两边各自看自己的期限，互不影响。
    pub(crate) fn on_deadline(&mut self) {
        let now = Instant::now();
        if self.recovery.due().is_some_and(|at| at <= now) {
            self.revive_core(now);
        }
        if self.control.is_due(now) {
            self.beat();
        }
        if self.services.due().is_some_and(|at| at <= now) {
            self.spawn_probe();
        }
    }

    /// 处理一条命令。
    pub(crate) fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Heartbeat {
                gen,
                reachable,
                result,
            } => self.on_heartbeat(gen, reachable, result),
            Cmd::Core(event) => self.on_core_event(event),
            Cmd::Probed(report) => {
                self.services.finish(report, Instant::now());
            }
            Cmd::Stun { gen, info } => {
                // 只有仍在跑的那一代 core 的探测结果才算数。
                if self.core.as_ref().is_some_and(|core| core.gen == gen) {
                    self.observation.stun(info);
                }
            }
            Cmd::Download { task, result } => self.on_download(task, result),
            Cmd::Launcher { task, result } => {
                self.on_launcher_result(task, result);
                // 启动器换完了：被它挡住的那份客户端包接着交接。
                self.advance_update();
            }
            Cmd::Settings(input, reply) => {
                let result = self.save_settings(input);
                if let Err(err) = &result {
                    self.notify(&mesh_text::format(
                        mesh_text::id::ENGINE_TEXT_SAVE_SETTINGS_FAILED,
                        &[&err],
                    ));
                }
                let snapshot = self.snapshot();
                let _ = reply.send(result.map(|()| snapshot).map_err(|err| err.to_string()));
            }
            Cmd::Reset(reply) => {
                let result = self.reset_config();
                let snapshot = self.snapshot();
                let _ = reply.send(result.map(|()| snapshot).map_err(|err| err.to_string()));
            }
            Cmd::RefreshAutostart(reply) => {
                self.refresh_autostart();
                let _ = reply.send(self.autostart.on());
            }
            Cmd::ApplyUpdate(reply) => {
                // 手动更新一次点掉两件：先换启动器，客户端包的交接会等它结束。
                // 第一步真换了启动器就算这次请求已经兑现——第二步看见的两份声明
                // 都被第一步清空了，不能据此回答「没有可装的」。
                let launcher_replaced = self.apply_pending_launcher();
                let result = match self.apply_update() {
                    Err(_) if launcher_replaced && self.update.declaration.is_none() => Ok(()),
                    result => result,
                };
                let _ = reply.send(result);
            }
            Cmd::Reconnect => {
                self.logf(
                    "app",
                    mesh_text::get(mesh_text::id::ENGINE_LOG_RECONNECT_MANUAL),
                );
                self.rebind();
                self.revive_now();
            }
        }
    }

    /// 一次心跳请求。没有身份就先从盘上读一遍；读不到就等设置页。
    fn beat(&mut self) {
        if self.identity.config().is_none() {
            self.reload_identity();
        }
        let Some(request) = self.beat_request() else {
            return;
        };
        // 结果回来之前不再发第二次：请求在途时没有“下一次联系控制面”的时刻。
        let gen = self.control.begin();
        let tx = self.self_tx.clone();
        let spawned = thread::Builder::new()
            .name("mesh-heartbeat".to_string())
            .spawn(move || {
                // 探测在心跳线程里做：它要等网络，最多几秒，不能挡住引擎循环。
                let runtime = Engine::runtime_report(request.core_running, request.rpc);
                let reachable = runtime.reachable;
                let result = request.api.heartbeat(
                    &request.hostname,
                    &request.hash,
                    &request.app_version,
                    &request.credential_id,
                    &request.services_hash,
                    &runtime,
                    HEARTBEAT_TIMEOUT,
                );
                let _ = tx.send(Cmd::Heartbeat {
                    gen,
                    reachable,
                    result,
                });
            });
        if let Err(err) = spawned {
            self.note_control_failure(&mesh_text::format(
                mesh_text::id::ENGINE_LOG_CONNECT_FAILED,
                &[&err],
            ));
        }
    }

    /// 这一轮心跳要上报的事实。取样在引擎线程里做，与发请求的线程无关。
    fn beat_request(&mut self) -> Option<BeatRequest> {
        let config = self.identity.config()?.clone();
        let key = match self.store.signing_key() {
            Ok(key) => key,
            Err(err) => {
                self.note_control_failure(&mesh_text::format(
                    mesh_text::id::ENGINE_TEXT_READ_DEVICE_KEY_FAILED,
                    &[&err],
                ));
                return None;
            }
        };
        let api = match remote::Client::new(&config.server_url, key) {
            Ok(api) => Arc::new(api),
            Err(err) => {
                // 地址不合规（明文连公网）与网络故障不是一回事，但对这一轮心跳的
                // 处置相同：不连，记一行，等下一次。
                self.note_control_failure(&err.to_string());
                return None;
            }
        };
        self.control.bind(Arc::clone(&api));
        Some(BeatRequest {
            api,
            hostname: self.identity.hostname(&self.config.hostname),
            hash: self.hash(),
            app_version: self.config.self_version.clone(),
            credential_id: self.credential_id(),
            services_hash: self.services.hash().to_string(),
            // core 的 RPC 地址跟着这一轮心跳带走：查询在心跳线程里做，别让一次
            // 阻塞的 RPC 把引擎循环拖住。
            core_running: self.core.is_some(),
            rpc: self.core_rpc_addr(),
        })
    }

    /// 心跳要报的运行时观测：core 在不在跑，以及它在 mesh 里有没有连上节点。
    ///
    /// 「在线」与「mesh 通」是两件事：心跳走公网，mesh 断了它照样通。这里报的是后者，
    /// 判据是 core 自己的连接状态——`ListPeer` 非空说明还有活隧道，路由表里除本机
    /// 外还有条目说明中继链路上的节点可达。两样都是握手成功的产物，比「已就绪」那种
    /// 只说明 TUN 建起来了的标志可靠，也不产生任何探测流量。
    ///
    /// 查不到（core 没起、RPC 超时）就是 `None`：那是「不知道」，不是「不通」。
    pub(crate) fn runtime_report(
        core_running: bool,
        rpc: Option<SocketAddr>,
    ) -> remote::RuntimeReport {
        remote::RuntimeReport {
            core_running,
            reachable: rpc.and_then(joined_mesh),
        }
    }

    /// 心跳结果：成功走唯一的响应处理，失败按退避排下一次。
    ///
    /// `gen` 不是当前代次就直接丢掉：那条结果说的是另一条连接上的事——它可能把
    /// 状态改回在线、用旧响应里的 URL 去下载、把旧控制面的配置与凭据落盘，甚至
    /// 按旧连接的 401 清掉刚换好的身份。
    pub(crate) fn on_heartbeat(
        &mut self,
        gen: u64,
        reachable: Option<bool>,
        result: Result<remote::Heartbeat, remote::Error>,
    ) {
        if !self.control.is_current(gen) {
            return;
        }
        // 探测结果跟着代次走：旧代次的那次测量说的是另一条连接上的事。
        self.observation.reachable(reachable);
        let api = match self.control.api() {
            Some(api) => api,
            None => return,
        };
        match result {
            Ok(heartbeat) => {
                self.control.succeeded(Instant::now(), clock::unix_now());
                self.on_beat(api, heartbeat);
            }
            Err(err) => {
                // 只有 401 说明这把钥匙不被接受；5xx（包括服务端 nonce 缓存饱和）是
                // 服务端自己的临时状况。两者都走控制面失败退避，都不动本地状态：
                // 身份就是本机那把钥匙，本地没有任何东西可以「清掉」。
                if matches!(err, remote::Error::Unauthorized { .. }) {
                    self.control.failed(Instant::now());
                    self.report_auth_rejected(&err);
                    return;
                }
                self.note_control_failure(&mesh_text::format(
                    mesh_text::id::ENGINE_LOG_HEARTBEAT_FAILED,
                    &[&err],
                ));
            }
        }
    }

    /// 一次成功心跳的响应处理。首次心跳与之后每一轮走同一段，没有“首轮”分支。
    fn on_beat(&mut self, api: Arc<remote::Client>, heartbeat: remote::Heartbeat) {
        // 凭据先落盘：core 只在下一次启动时读到它，`ensure_core` 会因为规格变化换进程。
        if let Some(credential) = heartbeat.credential.as_ref() {
            if self.save_credential(&api, credential) {
                self.logf(
                    "app",
                    mesh_text::get(mesh_text::id::ENGINE_LOG_CREDENTIAL_RECEIVED_RESTART),
                );
            }
        }
        self.declare_package(heartbeat.update.app.as_ref());
        // 启动器单独一路：控制面每次都带，客户端自己比摘要；下载放后台跑。
        self.apply_launcher(&api, heartbeat.update.launcher.as_ref());
        // 配置只在服务端记录的摘要与本地对不上时出现，出现就是整份正文。
        if let Some(config) = heartbeat.update.config.as_ref() {
            if config.hash != self.hash() {
                self.logf(
                    "app",
                    mesh_text::get(mesh_text::id::ENGINE_LOG_CONFIG_CHANGED_SYNC),
                );
            }
            self.apply_remote(config);
        }
        // 服务清单：服务端只在客户端报的 hash 不同时下发，这里按 hash 决定换不换。
        // 接收侧先按契约校验：整份不合约就丢弃（旧清单不动），单条不合约就丢该条，
        // 原因写日志。
        if let Some(services) = heartbeat.update.services.as_ref() {
            self.apply_services(services.clone());
        }
        // 心跳是节拍：自动安装、被推迟的提交与失败的下载都在这里推进。
        self.advance_update();
        // 规格比较与状态汇合只留这一个最终入口：上面每一步只写事实，换不换 core
        // 由这里按「期望规格 == 运行实例规格」定（缺凭据也要等下一轮心跳）。
        self.ensure_core_or_report();
    }

    /// 采纳一份下发的服务清单。丢弃原因逐条写进日志，供事后审计「为什么面板上没有
    /// 这条服务」；整份被丢弃时旧清单与旧结果保持不变。
    fn apply_services(&mut self, services: remote::Services) {
        match self.services.apply(services, Instant::now()) {
            Ok(Some(dropped)) => {
                for reason in dropped {
                    self.logf("app", &reason);
                }
            }
            Ok(None) => {}
            Err(reason) => self.logf("app", &reason),
        }
    }

    /// 记一次控制面失败：退避档位加一，下一次心跳排到退避之后。
    ///
    /// 取样失败（读私钥、起线程）与请求失败走同一条路径，否则前者会一直停在
    /// “connecting”而看起来什么都没发生。
    fn note_control_failure(&mut self, message: &str) {
        self.control.failed(Instant::now());
        self.fault.note(message);
        self.logf("app", message);
    }

    /// core 事件：只认当前这一代，其余都是主动停止/替换留下的迟到事件。
    pub(crate) fn on_core_event(&mut self, event: mesh_core::Event) {
        match event {
            mesh_core::Event::Started { gen, pid, node } => {
                let Some(core) = self.core.as_mut() else {
                    return;
                };
                if core.gen != gen {
                    return;
                }
                core.pid = pid;
                core.started_unix = clock::unix_now();
                self.recovery.ready(Instant::now());
                self.observation
                    .ready(&node, &self.identity.hints().network_name);
                // core 启动失败留下的错误不再成立；两个平面都正常时由 publish 收口。
                self.fault.unblock();
                self.logf(
                    "app",
                    &mesh_text::format(
                        mesh_text::id::ENGINE_LOG_CORE_READY,
                        &[&pid, &self.observation.local_ip()],
                    ),
                );
            }
            mesh_core::Event::StartFailed { gen, reason } => {
                if !self.core_matches(gen) {
                    return;
                }
                self.core = None;
                let msg =
                    mesh_text::format(mesh_text::id::ENGINE_LOG_CORE_START_FAILED, &[&reason]);
                self.fault.block(&msg);
                self.logf("app", &msg);
                self.core_failed();
            }
            mesh_core::Event::Exited { gen, err } => {
                if !self.core_matches(gen) {
                    return;
                }
                self.core = None;
                self.observation.stopped();
                let detail = err.unwrap_or_default();
                let suffix = if detail.is_empty() {
                    String::new()
                } else {
                    mesh_text::format(mesh_text::id::ENGINE_TEXT_EXITED_DETAIL, &[&detail])
                };
                self.logf(
                    "app",
                    &mesh_text::format(mesh_text::id::ENGINE_LOG_CORE_EXITED, &[&suffix]),
                );
                self.fault.note(mesh_text::get(
                    mesh_text::id::ENGINE_TEXT_CORE_NOT_RUNNING_RESTARTING,
                ));
                // 数据面没了但还在自动恢复：只留错误行，fault 归停手时用。
                self.core_failed();
            }
        }
    }

    /// 一次失败之后统一推进恢复计划。
    ///
    /// 同步的启动/停止失败与异步的 `StartFailed`/`Exited` 都只经由这里改档位与期限；
    /// 调用点只决定这次失败怎么显示（fault、错误行、日志），不各算一套次数。
    /// 一轮次数用完就挂起：core 没在跑，故障也还在，变的只是节奏。
    fn core_failed(&mut self) {
        self.recovery.fail(Instant::now());
        if self.recovery.halted() {
            let msg = self.crash_loop_message();
            self.fault.block(&msg);
            self.logf("app", &msg);
        }
    }

    /// 挂起到点：清掉挂起与停手原因，立刻开始下一轮。
    ///
    /// 故障文案也一起清掉——那句话说的是“已停止自动重拉”，而新一轮正在跑，留着它
    /// 界面会永远停在失败上。真正的原因仍由 core 自己的输出回答。
    fn resume_after_cooldown(&mut self, now: Instant) {
        self.recovery.retry_now(now);
        self.fault.unblock();
        self.logf(
            "app",
            &mesh_text::format(
                mesh_text::id::ENGINE_LOG_CORE_RETRY_ROUND,
                &[&(REVIVE_COOLDOWN.as_secs() / 60)],
            ),
        );
    }

    /// 停手时那句完整的话：重拉次数 + core 自己最后留下的错误。
    ///
    /// 具体原因只有 core 知道（网卡、权限、驱动），客户端能做的就是把那一行原样带到
    /// 用户眼前，而不是继续说“正在重启”。
    fn crash_loop_message(&self) -> String {
        let detail = self.core_tail.last().unwrap_or_else(|| {
            mesh_text::get(mesh_text::id::ENGINE_TEXT_CORE_NO_OUTPUT).to_string()
        });
        mesh_text::format(
            mesh_text::id::ENGINE_TEXT_CORE_CRASH_LOOP,
            &[
                &MAX_REVIVE_ATTEMPTS,
                &detail,
                &(REVIVE_COOLDOWN.as_secs() / 60),
            ],
        )
    }

    /// 到点的重拉：挂起到点先开新一轮，再按当前期望规格补一次启动。
    ///
    /// 启动/停止失败只经由 `core_failed` 推进一次计划，同步与异步不分档；输入还
    /// 不成立时这次到点无事可做，只把排期用掉。
    fn revive_core(&mut self, now: Instant) {
        if self.recovery.halted() {
            self.resume_after_cooldown(now);
        }
        // 这次尝试在本轮的序号：档位记的是已经失败过几次。
        let level = self.recovery.attempt.max(1);
        match self.ensure_core() {
            Ok(()) => {
                if self.core.is_some() {
                    self.logf(
                        "app",
                        mesh_text::get(mesh_text::id::ENGINE_LOG_CORE_REVIVED),
                    );
                }
            }
            Err(failure) => {
                let msg = mesh_text::format(
                    mesh_text::id::ENGINE_LOG_CORE_START_FAILED_ATTEMPT,
                    &[&level, &failure.message()],
                );
                self.fault.block(&msg);
                self.logf("app", &msg);
                if matches!(failure, CoreFailure::Attempt(_)) {
                    self.core_failed();
                } else {
                    // 输入不成立：这次到点没有可做的事，排期用掉，等输入变。
                    self.recovery.converged();
                }
            }
        }
    }

    /// 开始新的一轮控制面同步：在途结果作废，下一次心跳立刻发生。
    ///
    /// 换绑与“重新连接”都是用户在做一次新的开始：上一代身份留下的排期、档位与
    /// 挂起标记一起作废，否则引擎会继续按旧计划拒绝启动 core。
    pub(crate) fn rebind(&mut self) {
        self.control.rebind(Instant::now());
        self.recovery.reset();
        // 服务清单、探测结果与在途探测都归属身份代次：换过身份就一起作废。
        self.services.bind_identity(self.control.identity());
    }

    /// 手动重连：清掉挂起时写下的失败，立刻再排一次重拉。
    ///
    /// 用户按下它时网卡与权限通常已经修好，没有理由再等一轮间隔，更没有理由等挂起
    /// 到点：这里连次数也一起归零，新一轮从头算。
    pub(crate) fn revive_now(&mut self) {
        self.fault.unblock();
        self.recovery.retry_now(Instant::now());
    }

    /// 重读磁盘上的 `config.toml` 与 `credential.json`，重算身份摘要与提示字段。
    ///
    /// 只在启动与状态真的变化之后调用：这里会读文件与 stat，不能挂在快照轮询上。
    pub(crate) fn refresh_identity(&mut self) {
        self.identity.refresh(&self.store);
    }

    /// 从磁盘重读身份。首次启动、设置页与吊销都走这里，不另设状态。
    ///
    /// 读不出身份、或读到「没有身份」都是一次绑定失效：代次推进、旧连接丢掉，
    /// 在途的那一代请求回来时不再被接受。设置页的「删除本地配置」因此不必另写
    /// 一条失效路径——清完文件再走这里，旧的配置、凭据与发布声明就没有入口了。
    pub(crate) fn reload_identity(&mut self) {
        let now = Instant::now();
        match self.identity.reload(&self.store) {
            Loaded::Failed(err) => {
                let msg =
                    mesh_text::format(mesh_text::id::ENGINE_LOG_LOCAL_STATE_READ_FAILED, &[&err]);
                self.fault.block(&msg);
                self.logf("app", &msg);
                self.control.unbound();
                self.control.delay(Some(now + LOCAL_STATE_RETRY));
            }
            Loaded::Missing => {
                self.fault.clear();
                self.control.unbound();
            }
            Loaded::Configured(_) => {
                self.control.delay(Some(now));
            }
        }
        // 读到「没有身份」或读不出身份都是一次绑定失效（`unbound` 推进身份代次）：
        // 旧清单、旧探测结果与在途探测随之作废，不再排期。
        self.services.bind_identity(self.control.identity());
    }

    /// 重读系统里的自启状态。
    ///
    /// 查询失败时保留上一次的值：读不出来不等于任务没了，把状态自己跳回「未生效」
    /// 只会让人以为注册失败。
    pub(crate) fn refresh_autostart(&mut self) {
        // 判据要落到「这条任务会不会拉起现在这份安装」，所以得给它当前的启动器路径。
        let launcher = self
            .config
            .root
            .join(mesh_install::platform::launcher_name());
        match autostart::registered(&launcher, &self.config.data) {
            Ok(on) => self.autostart.observed(on),
            Err(err) => self.logf(
                "app",
                &mesh_text::format(mesh_text::id::ENGINE_LOG_READ_AUTOSTART_FAILED, &[&err]),
            ),
        }
    }

    /// 启动时注册开机自启：登录后自动把这台机器拉起来。
    ///
    /// 幂等——已经有指向这份安装（同一个数据根）的任务时什么也不改。失败只记一条
    /// 日志并留在 `autostart_error` 里给面板显示，不阻塞启动：自启不生效只影响下次
    /// 开机，不影响这次。
    pub(crate) fn register_autostart(&mut self) {
        if !autostart::SUPPORTED {
            return;
        }
        let launcher = self
            .config
            .root
            .join(mesh_install::platform::launcher_name());
        match autostart::register(&launcher, &self.config.data) {
            Ok(()) => {
                self.autostart.registered();
                self.logf(
                    "app",
                    mesh_text::get(mesh_text::id::ENGINE_LOG_AUTOSTART_REGISTERED),
                );
            }
            Err(err) => {
                self.autostart.failed(&err);
                self.logf(
                    "app",
                    &mesh_text::format(
                        mesh_text::id::ENGINE_LOG_AUTOSTART_REGISTER_FAILED,
                        &[&err],
                    ),
                );
            }
        }
    }

    fn notify(&self, message: &str) {
        let _ = self.notices.send(Notice::ActionFailed(message.to_string()));
    }

    pub(crate) fn logf(&self, source: &str, message: &str) {
        self.log.add(source, message);
    }

    /// 界面状态：只由两个生命周期与一个失败槽推导，没有处理器直接写它。
    ///
    /// | 事实 | 状态 |
    /// | --- | --- |
    /// | 有确定失败（本地状态、配置、core 启动） | `error` |
    /// | 没有本地配置（没有 client.json） | `unconfigured` |
    /// | 还没有任何输赢（没心跳结果、没失败、没排重拉） | `connecting` |
    /// | 心跳通且 core 就绪 | `online` |
    /// | 其余（控制面或 core 有一边没就绪） | `degraded` |
    pub(crate) fn status(&self) -> Status {
        if self.fault.blocked() {
            return Status::Error;
        }
        if self.identity.config().is_none() {
            return Status::Unconfigured;
        }
        if self.control.last_beat() == 0
            && self.control.failures() == 0
            && self.recovery.due().is_none()
        {
            return Status::Connecting;
        }
        if self.control.failures() == 0 && self.control.last_beat() > 0 && self.core_running() {
            Status::Online
        } else {
            Status::Degraded
        }
    }

    /// 两个平面都恢复了：上一次失败的原因不再成立。发布快照之前统一收口一次。
    ///
    /// 停手留下的 fault 不在此列：那里可能是“旧 core 停不掉”而 core 仍在跑，
    /// 收口掉它会让界面在停止自动重拉之后又显示成正常。
    pub(crate) fn settle(&mut self) {
        if self.recovery.halted() {
            return;
        }
        if self.core_running() && self.control.failures() == 0 && self.control.last_beat() > 0 {
            self.fault.clear();
        }
    }

    /// 发布一次快照。引擎每处理完一条消息调用它。
    ///
    /// 收口在前：两个平面都恢复之后，上一次失败的原因不再成立，这件事必须发生在
    /// 组装快照之前。快照本身是纯推导，不再事后修正任何字段。
    pub(crate) fn publish(&mut self) {
        self.settle();
        let hash = self.hash();
        let published = Published {
            snapshot: self.snapshot_with_hash(hash),
            rpc: self.core_rpc_addr(),
            // 与 rpc 分开取：core 还没就绪时 rpc 是 None，而代次已经是新的那一代。
            core_gen: self.core.as_ref().map(|core| core.gen).unwrap_or(0),
            // 服务视图只在清单或结果变化时重建；这里只是把已有视图交给快照。
            services: self.services.view().clone(),
        };
        self.cell.publish(published);
    }

    pub(crate) fn core_running(&self) -> bool {
        self.core
            .as_ref()
            .map(|core| core.pid != 0)
            .unwrap_or(false)
    }

    /// core 已经确认加载的身份：只有就绪（拿到 pid）的实例才算。
    pub(crate) fn confirmed_auth(&self) -> Option<&AuthMode> {
        self.core
            .as_ref()
            .filter(|core| core.pid != 0)
            .map(|core| &core.spec.auth)
    }

    fn core_matches(&self, gen: u64) -> bool {
        self.core
            .as_ref()
            .map(|core| core.gen == gen)
            .unwrap_or(false)
    }

    pub(crate) fn core_rpc_addr(&self) -> Option<SocketAddr> {
        self.core
            .as_ref()
            .filter(|core| core.pid != 0)
            .map(|core| core.rpc_addr)
    }

    /// 磁盘上 `config.toml` 的摘要；没有配置时为空串。
    ///
    /// 每次现算而不是记住服务端给过的值：文件被外部改坏时算出来的摘要就和服务端
    /// 记录的对不上，下一轮心跳会把正确配置重新要回来。
    pub(crate) fn hash(&self) -> String {
        match self.store.read_config() {
            Ok(Some(toml)) => config_digest(&toml),
            _ => String::new(),
        }
    }

    /// 停止 core：等它真的退出，失败就报出来（不能继续起第二个抢同一个虚拟 IP）。
    pub(crate) fn stop_core(&mut self) -> Result<(), String> {
        let Some(core) = self.core.take() else {
            return Ok(());
        };
        let (reply_tx, reply_rx) = channel();
        if self
            .core_tx
            .send(mesh_core::Cmd::Stop { reply: reply_tx })
            .is_err()
        {
            return Ok(());
        }
        match reply_rx.recv_timeout(STOP_REPLY_TIMEOUT) {
            Ok(Ok(())) => {
                self.observation.stopped();
                Ok(())
            }
            Ok(Err(err)) => {
                self.logf(
                    "app",
                    &mesh_text::format(mesh_text::id::ENGINE_LOG_STOP_CORE_FAILED, &[&err]),
                );
                self.core = Some(core);
                Err(err)
            }
            Err(_) => {
                let err = mesh_text::format(
                    mesh_text::id::ENGINE_TEXT_STOP_CORE_TIMEOUT,
                    &[&STOP_REPLY_TIMEOUT.as_secs()],
                );
                self.logf("app", &err);
                self.core = Some(core);
                Err(err)
            }
        }
    }

    /// 按磁盘上的配置启动 core（连接控制面之前）。
    fn start_core_from_disk(&mut self) {
        self.ensure_core_or_report();
        if self.core.is_some() {
            self.logf(
                "app",
                mesh_text::get(mesh_text::id::ENGINE_LOG_CORE_STARTED_FROM_DISK),
            );
        }
    }

    /// 期望规格：当前身份 + 磁盘配置 + 实际设备名 + 身份方式。
    ///
    /// `Ok(None)` 表示还没到能启动的时候（没有身份，或还没有配置）——不是失败。
    /// `Err` 表示配置在、但启动条件不成立（解析不了、没有凭据、私钥读不出）。
    pub(crate) fn desired_spec(&self) -> Result<Option<CoreSpec>, String> {
        let Some(config) = self.identity.config() else {
            return Ok(None);
        };
        let toml = match self.store.read_config() {
            Ok(Some(toml)) => toml,
            Ok(None) => return Ok(None),
            Err(err) => {
                return Err(mesh_text::format(
                    mesh_text::id::ENGINE_TEXT_CONFIG_UNREADABLE,
                    &[&err],
                ))
            }
        };
        let hints = parse_hints(&toml);
        if let Some(err) = hints.parse_error.as_deref() {
            return Err(mesh_text::format(
                mesh_text::id::ENGINE_TEXT_CONFIG_UNREADABLE,
                &[&err],
            ));
        }
        let auth = if hints.formal() {
            // 读不出来就不启动：正式节点没有私钥等于没有身份。
            self.store.secure_key().map_err(|err| {
                mesh_text::format(mesh_text::id::ENGINE_TEXT_READ_NODE_KEY_FAILED, &[&err])
            })?;
            AuthMode::Formal
        } else {
            match self.store.load_credential() {
                Ok(Some(credential)) => AuthMode::Credential(credential.id),
                Ok(None) => return Err(sync::no_credential()),
                Err(err) => {
                    return Err(mesh_text::format(
                        mesh_text::id::ENGINE_TEXT_READ_CREDENTIAL_FAILED,
                        &[&err],
                    ))
                }
            }
        };
        Ok(Some(CoreSpec {
            generation: identity_key(config),
            config_hash: config_digest(&toml),
            hostname: self.identity.hostname(&self.config.hostname),
            auth,
        }))
    }

    /// 让运行实例与期望规格一致：相同不重复拉起，不同就换进程。
    ///
    /// 这是“要不要换 core”的唯一判据；配置同步、改名、凭据轮换与重新绑定都汇到这里。
    /// 规则是完整的：**没有期望规格**（删了配置、清了身份、换绑之后还没拿到新配置）
    /// 同样要求没有运行实例。删文件只决定下一次读哪份配置，不决定那个已经连着旧网络
    /// 的进程会退——旧数据面与当前身份的关系不能只由磁盘清理保证。
    ///
    /// 自动恢复受恢复计划约束：同一份输入的再次尝试要等排期到点，心跳与启动都不能
    /// 越级重启；换了输入（新配置、新身份）属于新意图，计划随之作废，立即收敛。
    pub(crate) fn ensure_core(&mut self) -> Result<(), CoreFailure> {
        let desired = self.desired_spec().map_err(|err| {
            CoreFailure::Input(mesh_text::format(
                mesh_text::id::ENGINE_LOG_CORE_START_FAILED,
                &[&err],
            ))
        })?;
        // 输入变了就是新一轮：旧计划作废。原样再来一次才是「恢复」，要等排期。
        self.recovery.observe(desired.as_ref());
        if !self.recovery.allows(Instant::now()) {
            return Ok(());
        }
        let Some(spec) = desired else {
            self.stop_core().map_err(|err| {
                CoreFailure::Attempt(mesh_text::format(
                    mesh_text::id::ENGINE_LOG_STOP_CORE_FAILED,
                    &[&err],
                ))
            })?;
            self.recovery.converged();
            return Ok(());
        };
        if self.core.as_ref().map(|core| &core.spec) == Some(&spec) {
            self.recovery.converged();
            return Ok(());
        }
        self.stop_core().map_err(|err| {
            CoreFailure::Attempt(mesh_text::format(
                mesh_text::id::ENGINE_LOG_STOP_CORE_FAILED,
                &[&err],
            ))
        })?;
        self.start_core(spec).map_err(|err| {
            CoreFailure::Attempt(mesh_text::format(
                mesh_text::id::ENGINE_LOG_CORE_START_FAILED,
                &[&err],
            ))
        })?;
        self.recovery.converged();
        Ok(())
    }

    /// 收敛失败只记成一次确定失败，不向上抛：core 是数据面，控制面不可达不该让它跟着停。
    ///
    /// 失败原因由 `ensure_core` 自己写成完整的一句（启动失败与停止失败各有各的
    /// 说法），这里只负责让它可见。
    pub(crate) fn ensure_core_or_report(&mut self) {
        let Err(failure) = self.ensure_core() else {
            return;
        };
        let message = failure.message().to_string();
        self.fault.block(&message);
        self.logf("app", &message);
        // 同步的启动/停止失败同样要排下一次尝试：控制面不可达时没有心跳可以等。
        // 输入不成立不算一次启动失败：等下一轮心跳或保存设置把它变得可启动。
        if matches!(failure, CoreFailure::Attempt(_)) {
            self.core_failed();
        }
    }

    /// 启动一代 core。调用方已经确认这一代与运行实例不同。
    pub(crate) fn start_core(&mut self, spec: CoreSpec) -> Result<(), String> {
        self.refresh_identity();
        if self.identity.config().is_none() {
            return Err(mesh_text::get(mesh_text::id::ENGINE_TEXT_NOT_CONFIGURED).to_string());
        }
        let core_path = mesh_core::locate(&self.config.program_dir)?;
        let rpc_addr = sync::rpc_listen_addr()?;
        let identity = match &spec.auth {
            AuthMode::Formal => {
                let key = self.store.secure_key().map_err(|err| {
                    mesh_text::format(mesh_text::id::ENGINE_TEXT_READ_NODE_KEY_FAILED, &[&err])
                })?;
                mesh_core::Identity::Formal { key }
            }
            AuthMode::Credential(id) => match self.store.load_credential() {
                Ok(Some(credential)) if &credential.id == id => mesh_core::Identity::Credential {
                    id: credential.id,
                    secret: credential.secret,
                },
                Ok(_) => return Err(sync::no_credential()),
                Err(err) => {
                    return Err(mesh_text::format(
                        mesh_text::id::ENGINE_TEXT_READ_CREDENTIAL_FAILED,
                        &[&err],
                    ));
                }
            },
        };
        let start = mesh_core::StartSpec {
            gen: self.next_gen.wrapping_add(1),
            core_path: core_path.clone(),
            config_path: self.store.config_path(),
            work_dir: self.config.data.clone(),
            rpc_addr,
            hostname: spec.hostname.clone(),
            rpc_whitelist: sync::rpc_whitelist(),
            identity,
            // 就绪判据来自磁盘上这份配置；与 spec 的摘要同源。
            expect: mesh_core::Expect {
                hostname: self.identity.hints().hostname.clone(),
                ipv4: self.identity.hints().ipv4.clone(),
            },
        };
        self.next_gen = start.gen;
        self.core_path_used = core_path.display().to_string();
        self.core = Some(CoreRun {
            gen: start.gen,
            pid: 0,
            spec,
            rpc_addr,
            started_unix: 0,
        });
        // 新的一代从空开始：上一代的最后一行不能拿来解释这一代的失败。
        self.core_tail.clear();
        if self.core_tx.send(mesh_core::Cmd::Start(start)).is_err() {
            self.core = None;
            return Err(mesh_text::get(mesh_text::id::ENGINE_TEXT_CORE_THREAD_CLOSED).to_string());
        }
        Ok(())
    }

    /// 到点：把清单交给一个后台线程探测，结果回到 inbox。
    ///
    /// 与心跳同一个模式：线程只负责探测，换不换清单、接不接受结果都在引擎线程里判。
    /// 探测期间不会再开第二轮；清单在探测期间变了，`State` 只登记最新一份待生效轮次。
    /// 在途超过整轮预算时先判作废再重排，不再空等一个永远不回来的线程。
    fn spawn_probe(&mut self) {
        let now = Instant::now();
        if self.services.expire(now) {
            self.logf("app", "服务探测轮次超时：已取消并重新排期");
        }
        let Some(round) = self.services.start_round(now) else {
            return;
        };
        let tx = self.self_tx.clone();
        let identity = round.identity;
        let id = round.id;
        let hash = round.hash;
        let cancel = round.cancel;
        let targets = round.targets;
        let spawned = thread::Builder::new()
            .name("mesh-probe".to_string())
            .spawn(move || {
                let results = services::probe_round(&targets, services::PROBE_TIMEOUT, &cancel);
                let _ = tx.send(Cmd::Probed(services::Probed {
                    identity,
                    round: id,
                    hash,
                    results,
                    at: clock::unix_now(),
                }));
            });
        if spawned.is_err() {
            self.services.retry(Instant::now());
        }
    }

    fn start_stun_loop(&mut self) {
        self.stop_stun_loop();
        let cell = Arc::clone(&self.cell);
        let tx = self.self_tx.clone();
        let (stop_tx, stop_rx) = channel();
        thread::Builder::new()
            .name("mesh-stun".to_string())
            .spawn(move || loop {
                let published = cell.get();
                // core 不在跑时 rpc 是 None：省掉一次必然失败的查询。
                if let Some(addr) = published.rpc {
                    if let Ok(node) = mesh_etrpc::show_node_info(addr, Duration::from_secs(3)) {
                        if tx
                            .send(Cmd::Stun {
                                gen: published.core_gen,
                                info: node.stun,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
                // 用停止通道代替 sleep：退出不必等满一个刷新周期。
                match stop_rx.recv_timeout(STUN_REFRESH_INTERVAL) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            })
            .expect("启动 STUN 刷新线程失败");
        self.stun_stop = Some(stop_tx);
    }

    fn stop_stun_loop(&mut self) {
        if let Some(stop) = self.stun_stop.take() {
            let _ = stop.send(());
        }
    }

    /// 同步打一次心跳并把结果交给响应处理。只给单元测试用：生产走后台线程。
    #[cfg(test)]
    pub(crate) fn beat_now(&mut self) {
        let Some(request) = self.beat_request() else {
            return;
        };
        let gen = self.control.begin();
        let runtime = Engine::runtime_report(request.core_running, request.rpc);
        let result = request.api.heartbeat(
            &request.hostname,
            &request.hash,
            &request.app_version,
            &request.credential_id,
            &request.services_hash,
            &runtime,
            HEARTBEAT_TIMEOUT,
        );
        self.on_heartbeat(gen, runtime.reachable, result);
    }
}

/// 一次心跳请求的取样结果。
struct BeatRequest {
    api: Arc<remote::Client>,
    hostname: String,
    hash: String,
    app_version: String,
    credential_id: String,
    /// 已应用的服务清单 hash；空串表示没有清单。
    services_hash: String,
    /// 这一代 core 在不在跑（取样在引擎线程，探测在心跳线程）。
    core_running: bool,
    /// 这一代 core 的 RPC 地址：心跳线程拿它查 peer 与路由表（取样在引擎线程）。
    rpc: Option<SocketAddr>,
}

/// core 现在有没有连上 mesh。两个表都要看：`ListPeer` 只列直连，中继链路上的节点
/// 只出现在路由表里（`cost >= 1` 的条目，本机那一条是 0）。
fn joined_mesh(rpc: SocketAddr) -> Option<bool> {
    let peers = mesh_etrpc::list_peer(rpc, JOINED_QUERY_TIMEOUT);
    let routes = mesh_etrpc::list_route(rpc, JOINED_QUERY_TIMEOUT);
    // 两个都失败才是「不知道」：只要有一个答上来，就已经是关于这张表的结论。
    if peers.is_err() && routes.is_err() {
        return None;
    }
    Some(joined(
        peers.as_deref().unwrap_or_default(),
        routes.as_deref().unwrap_or_default(),
    ))
}

/// 判据本身：有活隧道（`ListPeer` 非空），或路由表里有本机以外的条目。
///
/// 本机那条路由的 `cost` 是 0，所以「只看得见自己」不算连上；中继链路上的节点只
/// 出现在路由表里，所以两张表都要看。
fn joined(peers: &[mesh_etrpc::Peer], routes: &[mesh_etrpc::Route]) -> bool {
    !peers.is_empty() || routes.iter().any(|route| route.cost >= 1)
}

/// 两次回环 RPC 各自的上限。心跳线程在等它，500ms 已经够宽。
const JOINED_QUERY_TIMEOUT: Duration = Duration::from_millis(500);

/// 一代 core 的代次：控制面地址。地址换了就是另一个控制面下发的配置。
fn identity_key(config: &ClientConfig) -> String {
    config.server_url.clone()
}

/// `config_hash`：`sha256(toml)` 的前 16 位十六进制。
pub(crate) fn config_digest(toml: &str) -> String {
    use sha2::{Digest, Sha256};
    let sum = Sha256::digest(toml.as_bytes());
    hex::encode(sum)[..16].to_string()
}

#[cfg(test)]
mod backoff_tests {
    use super::*;

    #[test]
    fn a_revive_round_stays_shorter_than_the_cooldown() {
        // 一轮要短到不拖住用户改完配置之后的等待；挂起要长到能盖住一次 PnP 自愈
        // （实测七分钟以上）。两者反过来就没有意义了。
        let round = REVIVE_INTERVAL * MAX_REVIVE_ATTEMPTS;
        assert!(round < REVIVE_COOLDOWN);
        assert!(REVIVE_COOLDOWN <= Duration::from_secs(30 * 60));
    }

    #[test]
    fn config_digest_is_the_first_16_hex_chars_of_sha256() {
        // 与 Go 的 configDigest 一致：sha256 全量十六进制的前 16 位。
        assert_eq!(config_digest(""), "e3b0c44298fc1c14");
        assert_eq!(config_digest("hostname = \"x\"\n").len(), 16);
    }
}

#[cfg(test)]
mod joined_tests {
    use super::*;
    use mesh_etrpc::{Peer, Route};

    fn route(cost: i32) -> Route {
        Route {
            cost,
            ..Route::default()
        }
    }

    #[test]
    fn an_empty_core_is_not_joined() {
        assert!(!joined(&[], &[]), "两张表都空说明谁都没连上");
    }

    #[test]
    fn a_route_to_ourselves_is_not_joined() {
        // 本机那条的 cost 是 0：它只说明路由表收敛了本机，不说明连上了别人。
        assert!(!joined(&[], &[route(0)]));
    }

    #[test]
    fn one_live_tunnel_or_one_remote_route_is_joined() {
        assert!(joined(&[Peer::default()], &[]), "有活隧道就算连上");
        assert!(joined(&[], &[route(1)]), "直连邻居的路由");
        assert!(joined(&[], &[route(0), route(2)]), "中继链路上的节点");
    }
}
