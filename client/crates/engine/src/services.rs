//! 服务清单与本机探测（contract/client.md「服务探测」）。
//!
//! 清单来自心跳的 `update.services`，探测在本机做：回答的是「这台机器现在连不连
//! 得到」，与 `runtime.reachable` 同一种口径。结果不经过控制面。
//!
//! 探测只有一个调度所有者：清单、结果、在途轮次与下一次期限都由 [`State`] 持有，
//! 引擎线程只在它的期限到点时启动一轮。轮次结果回来自带身份代次与轮次 id，晚到或
//! 换过清单的结果不改视图；同时在探的目标数由进程内共享预算封顶，跨轮次不叠加。

mod manifest;

use crate::views::{ServiceGroupView, ServiceItem, ServicesView};
use mesh_remote::{Service, Services};
use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 一轮探测的周期。
pub(crate) const PROBE_INTERVAL: Duration = Duration::from_secs(5);
/// 单目标超时：包含解析、建连/收发与协议处理。
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// 同时探测的目标数上限；这个预算在两个轮次之间共享（见 [`ProbeBudget`]）。
const PROBE_CONCURRENCY: usize = 8;
/// 整轮预算：超过它仍未回来，在途轮次判作废并重新排期，不再空等。
///
/// 100 个目标按 8 并发、单目标 2 秒算约 26 秒；预算留出解析与调度的余量，同时保证
/// 一个卡死的轮次最多占用这么久。
const PROBE_ROUND_BUDGET: Duration = Duration::from_secs(60);
/// http 跟随跳转的上限。
const MAX_REDIRECTS: u32 = 5;

/// 探测状态。`probing` 只表示「这一轮还没有结果」。
const STATE_ONLINE: &str = "online";
const STATE_UNEXPECTED: &str = "unexpected";
const STATE_OFFLINE: &str = "offline";
const STATE_PROBING: &str = "probing";

/// 一次探测的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    pub state: &'static str,
    /// 仅 http 且收到响应时有值。
    pub status_code: Option<u16>,
    /// 探测成功时的往返毫秒数。
    pub latency_ms: Option<u64>,
}

impl Default for ProbeResult {
    fn default() -> Self {
        Self {
            state: STATE_PROBING,
            status_code: None,
            latency_ms: None,
        }
    }
}

/// 一轮探测回来的结果。`identity` 与 `round` 一起把结果绑定到发出它的那一次探测：
/// 身份换代或轮次更早的结果都不许改视图。
pub struct Probed {
    pub identity: u64,
    pub round: u64,
    pub hash: String,
    pub results: BTreeMap<String, ProbeResult>,
    pub at: i64,
}

/// 交给探测线程的一轮工作。清单已经快照在 `targets` 里，不再回读引擎状态。
pub struct ProbeRound {
    pub id: u64,
    pub identity: u64,
    pub hash: String,
    /// 由调度所有者置位：清单变了或轮次超时就取消，探测线程尽快收手。
    pub cancel: Arc<AtomicBool>,
    pub targets: Vec<Service>,
}

/// 在途的那一轮（最多一个）。
struct InFlight {
    id: u64,
    identity: u64,
    hash: String,
    started: Instant,
    cancel: Arc<AtomicBool>,
}

/// 引擎持有的清单、探测结果、在途轮次与下一次探测期限。
#[derive(Default)]
pub struct State {
    /// 清单所属的控制面身份代次：换绑、重置、撤回之后旧代次的一切都作废。
    identity: u64,
    /// 当前清单；`None` 表示当前身份没有清单。
    list: Option<Services>,
    results: BTreeMap<String, ProbeResult>,
    /// 最近一轮完成的时刻（unix 秒）；0 表示还没探测过。
    probed_at: i64,
    /// 下一次探测到期的时刻；`None` 表示不排期（没有清单或在途）。
    due: Option<Instant>,
    /// 在途轮次；`None` 表示没有轮次在探。
    in_flight: Option<InFlight>,
    /// 在途期间清单又变了：只登记「最新一轮待生效」，清单本身已经应用。
    pending: bool,
    /// 轮次 id，只增不减：旧轮次晚到的结果按 id 丢掉。
    next_round: u64,
    /// 面板要读的视图，只在清单或结果变化时重建。
    view: ServicesView,
}

impl State {
    /// 已应用清单的 hash；空串表示当前身份没有清单。
    pub fn hash(&self) -> &str {
        self.list
            .as_ref()
            .map(|list| list.hash.as_str())
            .unwrap_or("")
    }

    /// 绑定控制面身份代次。代次变了说明旧清单、旧结果与在途轮次都不再属于当前
    /// 身份：全部作废并停止排期，等新身份的心跳重新下发清单。
    pub fn bind_identity(&mut self, identity: u64) {
        if self.identity == identity {
            return;
        }
        self.identity = identity;
        self.cancel_in_flight();
        self.in_flight = None;
        self.pending = false;
        self.list = None;
        self.results.clear();
        self.probed_at = 0;
        self.due = None;
        self.rebuild_view();
    }

    /// 换一份清单：hash 相同就不动；不同则校验、清空结果并安排一轮探测。
    ///
    /// 不合约的整份清单返回 `Err`（旧清单保持不动）；`Ok(None)` 表示 hash 相同没有
    /// 变化；`Ok(Some(dropped))` 表示已采用，`dropped` 是逐条丢弃原因，由调用方记录。
    pub fn apply(
        &mut self,
        services: Services,
        now: Instant,
    ) -> Result<Option<Vec<String>>, String> {
        if self.hash() == services.hash {
            return Ok(None);
        }
        let sanitized = manifest::sanitize(services)?;
        self.list = Some(sanitized.services);
        self.results.clear();
        self.probed_at = 0;
        if Self::has_targets(self.list.as_ref()) {
            if self.in_flight.is_some() {
                // 有在途工作：取消旧轮次，只登记最新一份待生效轮次（清单已应用）。
                self.cancel_in_flight();
                self.pending = true;
                self.due = None;
            } else {
                self.pending = false;
                self.due = Some(now);
            }
        } else {
            // 空清单：视图与摘要照实更新，但不排期、不起空线程。在途的那一轮不必再
            // 等结果：轮次已从在途表里摘掉，晚到的结果按「没有对应轮次」丢弃。
            self.cancel_in_flight();
            self.in_flight = None;
            self.pending = false;
            self.due = None;
        }
        self.rebuild_view();
        Ok(Some(sanitized.dropped))
    }

    /// 一轮探测的结果回来了。只有身份代次、轮次 id 与清单 hash 都对得上才更新视图；
    /// 探测期间换了清单就丢掉旧结果，并接着安排待生效的那一轮。
    pub fn finish(&mut self, report: Probed, now: Instant) {
        let Some(active) = self.in_flight.as_ref() else {
            return;
        };
        // 身份代次与轮次 id 都要对得上：换过身份、或这是更早一轮的结果，都不改视图。
        if active.id != report.round
            || active.identity != report.identity
            || report.identity != self.identity
        {
            return;
        }
        let current = active.hash == report.hash && self.hash() == report.hash;
        self.in_flight = None;
        if current {
            self.results = report.results;
            self.probed_at = report.at;
            self.rebuild_view();
        }
        self.schedule_next(now);
    }

    /// 在途轮次超过整轮预算：取消它并按待生效轮次（或下一周期）重排。
    /// 返回 true 表示这一次真的判了作废，调用方可以记一条日志。
    pub fn expire(&mut self, now: Instant) -> bool {
        let Some(active) = self.in_flight.as_ref() else {
            return false;
        };
        if now.saturating_duration_since(active.started) < PROBE_ROUND_BUDGET {
            return false;
        }
        self.cancel_in_flight();
        self.in_flight = None;
        self.schedule_next(now);
        true
    }

    /// 到点而这一轮还没发出去：取出这一轮的快照并清掉期限（`None` 表示不排期）。
    ///
    /// 只有空清单不排期；有清单但还不到期、或已有在途轮次时也返回 `None`。
    pub fn start_round(&mut self, now: Instant) -> Option<ProbeRound> {
        if self.in_flight.is_some() || !self.due.is_some_and(|due| due <= now) {
            return None;
        }
        let list = self.list.as_ref()?;
        let targets = Self::targets(list);
        if targets.is_empty() {
            self.due = None;
            return None;
        }
        self.next_round = self.next_round.wrapping_add(1);
        let round = ProbeRound {
            id: self.next_round,
            identity: self.identity,
            hash: list.hash.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            targets,
        };
        self.in_flight = Some(InFlight {
            id: round.id,
            identity: round.identity,
            hash: round.hash.clone(),
            started: now,
            cancel: Arc::clone(&round.cancel),
        });
        self.due = None;
        Some(round)
    }

    /// 这一轮没能发出去（起线程失败）：清掉在途标记，按待生效轮次或周期重排。
    pub fn retry(&mut self, now: Instant) {
        self.in_flight = None;
        self.schedule_next(now);
    }

    /// 下一次该被唤醒的时刻：平时是排期，在途时是整轮预算的到期点。
    pub fn due(&self) -> Option<Instant> {
        if let Some(active) = &self.in_flight {
            return Some(active.started + PROBE_ROUND_BUDGET);
        }
        self.due
    }

    /// 面板要读的视图。只在清单或结果变化时重建，无关事件直接复用。
    pub fn view(&self) -> &ServicesView {
        &self.view
    }

    /// 探测只按条目做：分组只影响展示，这里摊平一次，结果按 id 存。
    pub fn targets(list: &Services) -> Vec<Service> {
        list.groups
            .iter()
            .flat_map(|group| group.services.iter().cloned())
            .collect()
    }

    fn cancel_in_flight(&self) {
        if let Some(round) = &self.in_flight {
            round.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// 一轮结束后安排下一件事：还有待生效轮次就立刻开始，否则按周期；空清单不排期。
    fn schedule_next(&mut self, now: Instant) {
        let pending = std::mem::take(&mut self.pending);
        self.due = if !Self::has_targets(self.list.as_ref()) {
            None
        } else if pending {
            Some(now)
        } else {
            Some(now + PROBE_INTERVAL)
        };
    }

    fn has_targets(list: Option<&Services>) -> bool {
        list.is_some_and(|list| list.groups.iter().any(|group| !group.services.is_empty()))
    }

    fn rebuild_view(&mut self) {
        let hash = self.hash().to_string();
        let probed_at = self.probed_at;
        let groups = match &self.list {
            Some(list) => list
                .groups
                .iter()
                .map(|group| ServiceGroupView {
                    category: group.category.clone(),
                    items: group
                        .services
                        .iter()
                        .map(|service| self.item(service))
                        .collect(),
                })
                .collect(),
            None => Vec::new(),
        };
        self.view = ServicesView {
            hash,
            probed_at,
            interval_ms: PROBE_INTERVAL.as_millis() as u64,
            timeout_ms: PROBE_TIMEOUT.as_millis() as u64,
            groups,
        };
    }

    /// 一条服务的视图：清单字段加这一轮的结果；还没结果就是 `probing`。
    fn item(&self, service: &Service) -> ServiceItem {
        let result = self.results.get(&service.id).cloned().unwrap_or_default();
        ServiceItem {
            id: service.id.clone(),
            name: service.name.clone(),
            protocol: service.protocol.clone(),
            address: service.address.clone(),
            action: service.action.clone(),
            state: result.state.to_string(),
            status_code: result.status_code,
            latency_ms: result.latency_ms,
        }
    }
}

/// 跑一轮探测，返回 id → 结果。阻塞调用；调用方把它放在独立线程里。
///
/// 并发由进程内共享预算封顶：上一轮被取消但线程还没收手时，新一轮的每个目标都要
/// 先拿到预算才开始探测，跨轮次不会叠出两批 8 个目标。
pub fn probe_round(
    services: &[Service],
    timeout: Duration,
    cancel: &AtomicBool,
) -> BTreeMap<String, ProbeResult> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::with_capacity(services.len()));
    let workers = PROBE_CONCURRENCY.min(services.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                let index = next.fetch_add(1, Ordering::SeqCst);
                let Some(service) = services.get(index) else {
                    return;
                };
                let permit = ProbeBudget::shared().acquire();
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                let result = probe_one(service, timeout);
                results
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push((service.id.clone(), result));
                drop(permit);
            });
        }
    });
    results
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .into_iter()
        .collect()
}

/// 进程内所有探测轮次共享的并发预算。
struct ProbeBudget {
    limit: usize,
    in_use: Mutex<usize>,
    released: Condvar,
}

impl ProbeBudget {
    fn shared() -> &'static ProbeBudget {
        static BUDGET: OnceLock<ProbeBudget> = OnceLock::new();
        BUDGET.get_or_init(|| ProbeBudget::new(PROBE_CONCURRENCY))
    }

    fn new(limit: usize) -> ProbeBudget {
        ProbeBudget {
            limit,
            in_use: Mutex::new(0),
            released: Condvar::new(),
        }
    }

    /// 申请一个名额，返回的名额随 [`ProbePermit`] 一起释放。
    fn acquire(&self) -> ProbePermit<'_> {
        let mut used = self
            .in_use
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while *used >= self.limit {
            used = self
                .released
                .wait(used)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *used += 1;
        ProbePermit(self)
    }

    fn release(&self) {
        let mut used = self
            .in_use
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *used = used.saturating_sub(1);
        self.released.notify_one();
    }
}

struct ProbePermit<'a>(&'a ProbeBudget);

impl Drop for ProbePermit<'_> {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// 按协议探测一条服务；`timeout` 是这一条的总时限，解析也算在里面。
fn probe_one(service: &Service, timeout: Duration) -> ProbeResult {
    let started = Instant::now();
    let deadline = started + timeout;
    match service.protocol.as_str() {
        "tcp" => probe_tcp(&service.address, deadline, started),
        "a2s" => probe_udp(&service.address, A2S_INFO, a2s_reply, deadline, started),
        "quake3" => probe_udp(
            &service.address,
            Q3_GETINFO,
            quake3_reply,
            deadline,
            started,
        ),
        "http" => probe_http(&service.address, deadline, started),
        _ => offline(),
    }
}

/// tcp：建连成功即在线。
fn probe_tcp(address: &str, deadline: Instant, started: Instant) -> ProbeResult {
    let Some(addr) = resolve(address, deadline) else {
        return offline();
    };
    let Some(timeout) = remaining(deadline) else {
        return offline();
    };
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(_) => online(None, started.elapsed()),
        Err(_) => offline(),
    }
}

/// udp：发一个查询包，收到格式对得上、且对端就是本轮目标的应答才算在线。
fn probe_udp(
    address: &str,
    payload: &[u8],
    valid: fn(&[u8]) -> bool,
    deadline: Instant,
    started: Instant,
) -> ProbeResult {
    let Some(addr) = resolve(address, deadline) else {
        return offline();
    };
    // 套接字按目标解析出来的地址族建立：IPv6 目标不能用 IPv4 的本地端点。
    let local = match addr {
        SocketAddr::V4(_) => "0.0.0.0:0",
        SocketAddr::V6(_) => "[::]:0",
    };
    let Ok(socket) = UdpSocket::bind(local) else {
        return offline();
    };
    let Some(timeout) = remaining(deadline) else {
        return offline();
    };
    let _ = socket.set_read_timeout(Some(timeout));
    let _ = socket.set_write_timeout(Some(timeout));
    if socket.send_to(payload, addr).is_err() {
        return offline();
    }
    let mut buffer = [0u8; 1400];
    match socket.recv_from(&mut buffer) {
        Ok((n, peer)) if peer == addr && valid(&buffer[..n]) => online(None, started.elapsed()),
        _ => offline(),
    }
}

/// http：最终响应的状态码决定结论，跳转由 ureq 跟随。
fn probe_http(address: &str, deadline: Instant, started: Instant) -> ProbeResult {
    let Some(timeout) = remaining(deadline) else {
        return offline();
    };
    let agent = ureq::AgentBuilder::new()
        .timeout(timeout)
        .redirects(MAX_REDIRECTS)
        .build();
    match agent.get(address).call() {
        Ok(response) => classify_http(response.status(), started),
        // ureq 把 >=400 转成 `Error::Status`：收到了编号有效的非 2xx 响应，保留
        // 状态码（面板据此显示「异常 N」），但不判在线。
        Err(ureq::Error::Status(code, _)) => classify_http(code, started),
        Err(ureq::Error::Transport(_)) => offline(),
    }
}

/// HTTP 的最终状态分类：只有 2xx 在线；没有可跟随后继的最终 3xx 按离线；其余
/// 带编号的非 2xx 是「收到响应但服务不可用」。
fn classify_http(status: u16, started: Instant) -> ProbeResult {
    match status {
        200..=299 => online(Some(status), started.elapsed()),
        300..=399 => offline_with(Some(status)),
        400..=599 => unexpected(status, started.elapsed()),
        _ => offline_with(Some(status)),
    }
}

/// 解析 `host:port`；解析用掉的时间算在单目标时限里。
fn resolve(address: &str, deadline: Instant) -> Option<SocketAddr> {
    let addr = address.to_socket_addrs().ok()?.next()?;
    remaining(deadline).map(|_| addr)
}

/// 距单目标时限还剩多少；已经用完时返回 `None`。
fn remaining(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
}

fn online(status: Option<u16>, elapsed: Duration) -> ProbeResult {
    ProbeResult {
        state: STATE_ONLINE,
        status_code: status,
        latency_ms: Some(elapsed.as_millis() as u64),
    }
}

fn unexpected(status: u16, elapsed: Duration) -> ProbeResult {
    ProbeResult {
        state: STATE_UNEXPECTED,
        status_code: Some(status),
        latency_ms: Some(elapsed.as_millis() as u64),
    }
}

fn offline() -> ProbeResult {
    ProbeResult {
        state: STATE_OFFLINE,
        status_code: None,
        latency_ms: None,
    }
}

/// 离线但保留了收到的状态码（例如没有可用后继跳转的最终 3xx）。
fn offline_with(status: Option<u16>) -> ProbeResult {
    ProbeResult {
        state: STATE_OFFLINE,
        status_code: status,
        latency_ms: None,
    }
}

/// A2S_INFO（Source 引擎）：响应是 `FF FF FF FF` 加 `I`（信息）或 `A`（挑战）。
const A2S_INFO: &[u8] = b"\xff\xff\xff\xffTSource Engine Query\x00";

fn a2s_reply(data: &[u8]) -> bool {
    data.len() >= 5 && data[..4] == [0xff, 0xff, 0xff, 0xff] && (data[4] == b'I' || data[4] == b'A')
}

/// Quake3 的 getinfo：响应是 `FF FF FF FF` 加 `infoResponse`。
const Q3_GETINFO: &[u8] = b"\xff\xff\xff\xffgetinfo\n";

fn quake3_reply(data: &[u8]) -> bool {
    data.len() > 4
        && data[..4] == [0xff, 0xff, 0xff, 0xff]
        && data[4..].starts_with(b"infoResponse")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_remote::{Service, ServiceGroup};

    fn service(id: &str, protocol: &str, address: &str) -> Service {
        Service {
            id: id.into(),
            name: "n".into(),
            protocol: protocol.into(),
            address: address.into(),
            action: "copy".into(),
        }
    }

    /// 一组服务；测试只关心条目本身。
    fn group(category: &str, services: Vec<Service>) -> ServiceGroup {
        ServiceGroup {
            category: category.into(),
            services,
        }
    }

    fn list(hash: &str, services: Vec<Service>) -> Services {
        Services {
            hash: hash.into(),
            groups: vec![group("游戏", services)],
        }
    }

    fn run_probe(services: &[Service], timeout: Duration) -> BTreeMap<String, ProbeResult> {
        let cancel = AtomicBool::new(false);
        probe_round(services, timeout, &cancel)
    }

    #[test]
    fn reply_shapes_are_recognised() {
        assert!(a2s_reply(b"\xff\xff\xff\xffI...."));
        assert!(a2s_reply(b"\xff\xff\xff\xffA"));
        assert!(!a2s_reply(b"\xff\xff\xff\xffD"));
        assert!(!a2s_reply(b"short"));
        assert!(quake3_reply(b"\xff\xff\xff\xffinfoResponse\n..."));
        assert!(!quake3_reply(b"\xff\xff\xff\xffstatusResponse"));
    }

    #[test]
    fn a_new_list_resets_results_and_schedules_a_round() {
        let mut state = State::default();
        let now = Instant::now();
        let applied = state
            .apply(list("h1", vec![service("s", "tcp", "127.0.0.1:1")]), now)
            .unwrap();
        assert!(applied.is_some());
        assert_eq!(state.hash(), "h1");
        assert_eq!(state.due(), Some(now));

        let round = state.start_round(now).expect("到期应开一轮");
        assert_eq!(round.hash, "h1");
        assert_eq!(round.identity, 0);
        assert!(state.due().is_some(), "在途时要按整轮预算唤醒来收尾");
        state.finish(
            Probed {
                identity: round.identity,
                round: round.id,
                hash: round.hash,
                results: BTreeMap::from([(
                    "s".into(),
                    ProbeResult {
                        state: STATE_ONLINE,
                        status_code: None,
                        latency_ms: Some(3),
                    },
                )]),
                at: 7,
            },
            now,
        );
        let view = state.view();
        assert_eq!(view.groups[0].category, "游戏");
        assert_eq!(view.groups[0].items[0].state, "online");
        assert_eq!(view.groups[0].items[0].latency_ms, Some(3));
        assert_eq!(view.probed_at, 7);

        // 同一份清单不重置结果，也不重排探测。
        assert!(state.apply(list("h1", vec![]), now).unwrap().is_none());

        // 换清单之后，旧清单的结果不能落到新清单上。
        assert!(state
            .apply(list("h2", vec![service("s", "tcp", "127.0.0.1:1")]), now,)
            .unwrap()
            .is_some());
        state.finish(
            Probed {
                identity: 0,
                round: round.id,
                hash: "h1".into(),
                results: BTreeMap::from([(
                    "s".into(),
                    ProbeResult {
                        state: STATE_ONLINE,
                        ..Default::default()
                    },
                )]),
                at: 9,
            },
            now,
        );
        assert_eq!(state.view().groups[0].items[0].state, "probing");
    }

    #[test]
    fn an_invalid_list_is_discarded_and_the_old_one_kept() {
        let mut state = State::default();
        let now = Instant::now();
        state
            .apply(list("h1", vec![service("s", "tcp", "127.0.0.1:1")]), now)
            .unwrap();
        let too_many: Vec<Service> = (0..101)
            .map(|index| service(&format!("s{index}"), "tcp", "127.0.0.1:1"))
            .collect();
        let err = state
            .apply(list("h2", too_many), now)
            .expect_err("超过条数上限的清单必须整份丢弃");
        assert!(err.contains("条目数"), "err = {err}");
        assert_eq!(state.hash(), "h1", "旧清单保持不变");
        assert_eq!(state.view().groups[0].items.len(), 1);
    }
    #[test]
    fn a_late_round_with_another_identity_is_ignored() {
        let mut state = State::default();
        let now = Instant::now();
        state
            .apply(list("h1", vec![service("s", "tcp", "127.0.0.1:1")]), now)
            .unwrap();
        let round = state.start_round(now).expect("应开一轮");
        state.bind_identity(1);
        assert_eq!(state.hash(), "", "换身份后当前身份没有清单");
        assert!(state.view().groups.is_empty());
        assert_eq!(state.due(), None, "没有清单就不排期");
        state.finish(
            Probed {
                identity: round.identity,
                round: round.id,
                hash: round.hash,
                results: BTreeMap::from([(
                    "s".into(),
                    ProbeResult {
                        state: STATE_ONLINE,
                        ..Default::default()
                    },
                )]),
                at: 9,
            },
            now,
        );
        assert_eq!(state.hash(), "");
        assert!(state.view().groups.is_empty(), "旧身份的结果不许改视图");
    }

    #[test]
    fn an_empty_list_stops_scheduling_but_keeps_the_view() {
        let mut state = State::default();
        let now = Instant::now();
        state
            .apply(list("h1", vec![service("s", "tcp", "127.0.0.1:1")]), now)
            .unwrap();
        state.start_round(now).expect("第一轮应开");
        let cleared = Services {
            hash: String::new(),
            groups: Vec::new(),
        };
        assert!(state.apply(cleared, now).unwrap().is_some());
        assert_eq!(state.hash(), "");
        assert_eq!(state.due(), None, "空清单不排期");
        assert!(state.view().groups.is_empty());
        assert!(state.start_round(now).is_none(), "空清单不起空线程");
    }

    #[test]
    fn a_list_change_while_probing_only_keeps_the_latest_pending_round() {
        let mut state = State::default();
        let now = Instant::now();
        state
            .apply(list("h1", vec![service("a", "tcp", "127.0.0.1:1")]), now)
            .unwrap();
        let first = state.start_round(now).expect("应开一轮");

        // 在途期间清单连换两次：只登记最新一份待生效，旧轮次被取消。
        state
            .apply(list("h2", vec![service("b", "tcp", "127.0.0.1:2")]), now)
            .unwrap();
        state
            .apply(list("h3", vec![service("c", "tcp", "127.0.0.1:3")]), now)
            .unwrap();
        assert!(first.cancel.load(Ordering::SeqCst), "旧轮次必须被取消");
        assert!(state.start_round(now).is_none(), "在途时不启动第二轮");

        // 旧轮次回来：结果作废，但立刻安排最新待生效的那一轮。
        state.finish(
            Probed {
                identity: first.identity,
                round: first.id,
                hash: first.hash,
                results: BTreeMap::from([(
                    "a".into(),
                    ProbeResult {
                        state: STATE_ONLINE,
                        ..Default::default()
                    },
                )]),
                at: 9,
            },
            now,
        );
        assert_eq!(state.hash(), "h3");
        assert_eq!(state.due(), Some(now), "待生效轮次立刻开始");
        let next = state.start_round(now).expect("应开最新一轮");
        assert_eq!(next.hash, "h3");
        assert_eq!(next.targets[0].id, "c");
    }

    #[test]
    fn an_overdue_round_is_abandoned_and_rescheduled() {
        let mut state = State::default();
        let now = Instant::now();
        state
            .apply(list("h1", vec![service("s", "tcp", "127.0.0.1:1")]), now)
            .unwrap();
        let round = state.start_round(now).expect("应开一轮");
        assert!(!state.expire(now + PROBE_ROUND_BUDGET / 2));
        assert!(state.expire(now + PROBE_ROUND_BUDGET + Duration::from_secs(1)));
        assert!(round.cancel.load(Ordering::SeqCst));
        assert!(state
            .due()
            .is_some_and(|due| due > now + PROBE_ROUND_BUDGET));
    }

    #[test]
    fn tcp_probe_reports_online_then_offline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr").to_string();
        let results = run_probe(&[service("s", "tcp", &address)], Duration::from_millis(500));
        assert_eq!(results["s"].state, "online");
        drop(listener);
        let results = run_probe(&[service("s", "tcp", &address)], Duration::from_millis(200));
        assert_eq!(results["s"].state, "offline");
    }

    /// 起一个只回一次 HTTP 响应的服务端。
    fn http_server(response: &'static [u8]) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr").to_string();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = std::io::Read::read(&mut stream, &mut buffer);
                let _ = std::io::Write::write_all(&mut stream, response);
            }
        });
        address
    }

    #[test]
    fn http_is_online_only_for_a_final_2xx() {
        let address = http_server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        let results = run_probe(
            &[service("s", "http", &format!("http://{address}/"))],
            Duration::from_millis(500),
        );
        assert_eq!(results["s"].state, "online");
        assert_eq!(results["s"].status_code, Some(200));

        let address = http_server(b"HTTP/1.1 500 Boom\r\nContent-Length: 0\r\n\r\n");
        let results = run_probe(
            &[service("s", "http", &format!("http://{address}/"))],
            Duration::from_millis(500),
        );
        assert_eq!(results["s"].state, "unexpected");
        assert_eq!(results["s"].status_code, Some(500));

        // 没有 Location 的 3xx 已经是最终响应：没有可跟随的后继，判离线。
        let address = http_server(b"HTTP/1.1 304 Not Modified\r\n\r\n");
        let results = run_probe(
            &[service("s", "http", &format!("http://{address}/"))],
            Duration::from_millis(500),
        );
        assert_eq!(results["s"].state, "offline");
        assert_eq!(results["s"].status_code, Some(304));
    }

    #[test]
    fn udp_requires_the_reply_to_come_from_the_target() {
        let target = UdpSocket::bind("127.0.0.1:0").expect("bind");
        let address = target.local_addr().expect("addr").to_string();
        // 从别的套接字冒充应答：必须判离线。
        let impostor = UdpSocket::bind("127.0.0.1:0").expect("bind");
        let spoof = std::thread::spawn(move || {
            let mut buffer = [0u8; 64];
            let (_, client) = target.recv_from(&mut buffer).expect("收到查询");
            let _ = impostor.send_to(b"\xff\xff\xff\xffIspoof", client);
            drop(target);
        });
        let results = run_probe(&[service("s", "a2s", &address)], Duration::from_millis(500));
        assert_eq!(results["s"].state, "offline", "对端不符不能判在线");
        spoof.join().expect("冒充线程");

        // 真正的目标自己应答：在线。
        let target = UdpSocket::bind("127.0.0.1:0").expect("bind");
        let address = target.local_addr().expect("addr").to_string();
        let honest = std::thread::spawn(move || {
            let mut buffer = [0u8; 64];
            let (_, client) = target.recv_from(&mut buffer).expect("收到查询");
            let _ = target.send_to(b"\xff\xff\xff\xffIinfo", client);
        });
        let results = run_probe(&[service("s", "a2s", &address)], Duration::from_millis(500));
        assert_eq!(results["s"].state, "online");
        honest.join().expect("应答线程");
    }

    #[test]
    fn the_budget_never_hands_out_more_than_its_limit() {
        // 名额用满之后，下一次申请必须等到有人释放（跨轮次共享的就是这一条）。
        let budget = Arc::new(ProbeBudget::new(1));
        let held = budget.acquire();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let waiter = {
            let budget = Arc::clone(&budget);
            std::thread::spawn(move || {
                let permit = budget.acquire();
                let _ = ready_tx.send(());
                drop(permit);
            })
        };
        assert!(
            ready_rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "名额没释放就不该发出去"
        );
        drop(held);
        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("释放后应拿到名额");
        waiter.join().expect("等待线程");
    }
}
