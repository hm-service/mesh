//! 展示事实与对外发布的只读视图：状态快照、服务页与本机观测。
//!
//! 这些结构就是面板 JSON 的形状（对应 Go 的 `engine/views.go` 与
//! `client/frontend/src/api/types.ts`），所以字段名用 camelCase、字段集合逐条对齐。
//! 这里不反向修改领域状态：观测与错误行只有本模块的转换能改，快照是它们的派生值。

use crate::autostart;
use crate::run::Engine;
use mesh_core::{NodeInfo, StunInfo};
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};

/// 设置页需要的状态。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub status: String,
    pub server_url: String,
    /// 本机设备公钥（标准 base64）。设备身份就是它，管理员把它填进「新建设备」。
    pub pubkey: String,
    pub hostname: String,
    /// 配置里保存的设备名；空表示用本机主机名。
    pub hostname_set: String,
    pub config_hash: String,
    /// 实际使用的 core 路径。
    pub core_path_used: String,
    /// 安装根里的启动器（`mesh` / `mesh.exe`）：开机自启注册的就是它。
    pub launcher_path: String,
    pub core_running: bool,
    pub core_pid: u32,
    pub core_version: String,
    /// 本代 core 拉起的时间（unix 秒），0 表示还没起来。
    pub core_started_at: i64,
    pub local_ip: String,
    /// VPN 通不通：最近一次心跳里 core 报的连通状态。缺失表示还没有结论
    /// （core 没起来，或那一刻查不到它）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reachable: Option<bool>,
    /// STUN 探测到的公网出口地址；core 还没探完时是空数组（不是 null）。
    pub public_ips: Vec<String>,
    pub nat_type_udp: String,
    pub nat_type_tcp: String,
    pub network_name: String,
    /// `formal`（节点私钥）/ `credential`（凭据），空表示还没有身份。
    pub auth_mode: String,
    pub credential_expiry: i64,
    pub config_updated_at: i64,
    pub encryption: String,
    pub last_heartbeat: i64,
    /// 与主控平面通了没有：`true` 已连接、`false` 试过但失败、缺失表示还没有结果。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_connected: Option<bool>,
    pub last_error: String,
    pub app_version: String,
    /// 空 / `downloading` / `ready` / `error`。
    pub update_state: String,
    pub update_version: String,
    pub update_notes: String,
    pub update_error: String,
    pub autostart_supported: bool,
    pub autostart_enabled: bool,
    /// 启动时注册自启失败的原因；空串表示已注册（或这个平台由服务管理器管）。
    pub autostart_error: String,
}

/// 引擎发布给其它线程的只读视图。
///
/// 除快照外还带两样别的线程要用、但不该回问引擎的东西：服务页的数据，以及面板
/// 自己查 core 时需要的 rpc 地址与代次（`rpc` 为 `None` 表示本代 core 没在跑，面板
/// 直接返回空节点表，与 Go 的 `Dashboard` 在 core 未运行时一致）。
#[derive(Debug, Clone, Default)]
pub struct Published {
    pub snapshot: Snapshot,
    pub rpc: Option<SocketAddr>,
    /// 服务页要读的清单与探测结果。
    pub services: ServicesView,
    /// 本代 core 的代次（引擎分配，每起一代加一）；0 表示还没有 core 进过。
    ///
    /// 与 `rpc` 一起构成「哪个 core 实例」：重启后即使复用同一个回环端口，代次也不同，
    /// 面板的查询缓存按这一对值绑定，core 换代即失效。
    pub core_gen: u64,
}

/// 服务页要读的清单与探测结果（面板 JSON 的形状，见 contract/client.md
/// 「服务探测」）。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServicesView {
    /// 当前清单的 hash；没有清单时是空串。
    pub hash: String,
    /// 最近一轮完成的时刻（unix 秒）；还没探测过为 0。
    pub probed_at: i64,
    pub interval_ms: u64,
    pub timeout_ms: u64,
    /// 分组顺序与下发的清单一致，组内条目也保持下发顺序。
    pub groups: Vec<ServiceGroupView>,
}

/// 服务页的一组：分类名与这一轮的结果。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceGroupView {
    pub category: String,
    pub items: Vec<ServiceItem>,
}

/// 清单里的一条服务与它这一轮的结果。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceItem {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub address: String,
    pub action: String,
    /// `online` / `unexpected` / `offline` / `probing`。
    pub state: String,
    /// 仅 http 且收到响应时出现。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    /// 探测成功的往返毫秒数；其余省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
}

/// 跨线程共享的全部可变状态：一个 `RwLock<Arc<Published>>`。
///
/// 引擎每处理完一条消息换一次 `Arc`；面板与托盘只读，一次请求 clone 一个 `Arc`，
/// 不复制快照。引擎阻塞在 HTTP 或 core 命令上时，面板读的仍是上一份快照。
pub struct StateCell(RwLock<Arc<Published>>);

impl StateCell {
    pub fn new(published: Published) -> StateCell {
        StateCell(RwLock::new(Arc::new(published)))
    }

    pub fn get(&self) -> Arc<Published> {
        Arc::clone(
            &self
                .0
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    /// 只有引擎线程调用。
    pub fn publish(&self, published: Published) {
        *self
            .0
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(published);
    }
}

/// 本代 core 与最近一次心跳观测到的本机事实。
///
/// 没有独立状态机：只由 core 事件与心跳结果覆盖、清空，快照从这里取值。
#[derive(Default)]
pub(crate) struct Observation {
    local_ip: String,
    core_version: String,
    network_name: String,
    stun: StunInfo,
    /// 最近一次心跳的观测结果：core 在 mesh 里有没有连上节点。`None` 表示那一刻
    /// 没有可查的 core（RPC 地址还没出来或查询失败），是「不知道」而不是「不通」。
    reachable: Option<bool>,
}

impl Observation {
    /// core 就绪：记下这一代观测到的事实。
    pub(crate) fn ready(&mut self, node: &NodeInfo, network_name: &str) {
        self.local_ip = strip_cidr(&node.ipv4).to_string();
        self.core_version = node.version.clone();
        self.stun = node.stun.clone();
        if !network_name.is_empty() {
            self.network_name = network_name.to_string();
        }
    }

    /// 数据面没了（退出、被停、配置要换）：地址与连通结论都不再成立。
    pub(crate) fn stopped(&mut self) {
        self.local_ip.clear();
    }

    /// 换身份：连版本与网络名一起清，下一台控制面下发的配置还没来。
    pub(crate) fn reset(&mut self) {
        self.local_ip.clear();
        self.core_version.clear();
        self.network_name.clear();
    }

    pub(crate) fn stun(&mut self, info: StunInfo) {
        self.stun = info;
    }

    /// 心跳线程这一次查到的连通状态；`None` 是「不知道」。
    pub(crate) fn reachable(&mut self, reachable: Option<bool>) {
        self.reachable = reachable;
    }

    pub(crate) fn local_ip(&self) -> &str {
        &self.local_ip
    }

    pub(crate) fn core_version(&self) -> &str {
        &self.core_version
    }

    pub(crate) fn network_name(&self) -> &str {
        &self.network_name
    }

    pub(crate) fn stun_info(&self) -> &StunInfo {
        &self.stun
    }

    /// VPN 通不通：TUN 还没拿到地址时没有结论，有地址时才看 core 报的连通状态
    /// （`None` 表示那一刻查不到 core）。三种取值正好对应托盘的三句话：已连接 /
    /// 连接中 / 未连接。
    pub(crate) fn vpn_reachable(&self) -> Option<bool> {
        if self.local_ip.is_empty() {
            return None;
        }
        self.reachable
    }
}

/// 界面上那句错误行的两个来源。
#[derive(Default)]
pub(crate) struct Fault {
    /// 最近一次失败的说明。
    last: String,
    /// 需要人看一眼的失败（本地状态、配置、core 启动）；非空时覆盖 `last`。
    blocking: String,
}

impl Fault {
    /// 记一次失败说明。
    pub(crate) fn note(&mut self, message: &str) {
        self.last = message.to_string();
    }

    /// 记一次需要人看一眼的失败。
    pub(crate) fn block(&mut self, message: &str) {
        self.blocking = message.to_string();
    }

    /// 那一次失败不再成立。
    pub(crate) fn unblock(&mut self) {
        self.blocking.clear();
    }

    /// 两个都清：换身份是另一次开始。
    pub(crate) fn clear(&mut self) {
        self.last.clear();
        self.blocking.clear();
    }

    /// 面板上要显示的那一句。
    pub(crate) fn shown(&self) -> &str {
        if self.blocking.is_empty() {
            &self.last
        } else {
            &self.blocking
        }
    }

    /// 有没有需要人看一眼的失败。界面状态只由它判成 `error`。
    pub(crate) fn blocked(&self) -> bool {
        !self.blocking.is_empty()
    }
}

/// 配置里写的 ipv4 带掩码，界面上只显示地址。
pub(crate) fn strip_cidr(ip: &str) -> &str {
    match ip.find('/') {
        Some(index) => &ip[..index],
        None => ip,
    }
}

impl Engine {
    /// 当前状态快照。不查询 core、不碰网络，只读引擎自己的状态与磁盘上的摘要。
    pub(crate) fn snapshot(&self) -> Snapshot {
        self.snapshot_with_hash(self.hash())
    }

    /// snapshot 用调用方已经算好的配置摘要。一次 publish 里快照与心跳必须用同一份
    /// 摘要：各读一次文件、各算一次，两次取样之间外部改了文件就会自相矛盾。
    pub(crate) fn snapshot_with_hash(&self, hash: String) -> Snapshot {
        let core_running = self.core_running();
        let mut snapshot = Snapshot {
            status: self.status().as_str().to_string(),
            server_url: String::new(),
            // 公钥在配置之前就有：它正是「把哪台设备建进控制台」的凭据。
            pubkey: self
                .store
                .signing_key()
                .map(|key| mesh_state::public_key_base64(&key))
                .unwrap_or_default(),
            hostname: self.config.hostname.clone(),
            hostname_set: String::new(),
            config_hash: hash,
            core_path_used: self.core_path_used.clone(),
            launcher_path: self
                .config
                .root
                .join(mesh_install::platform::launcher_name())
                .display()
                .to_string(),
            core_running,
            core_pid: 0,
            core_version: self.observation.core_version().to_string(),
            core_started_at: 0,
            local_ip: self.observation.local_ip().to_string(),
            reachable: self.observation.vpn_reachable(),
            public_ips: self.observation.stun_info().public_ips.clone(),
            nat_type_udp: self.observation.stun_info().udp_nat_type.clone(),
            nat_type_tcp: self.observation.stun_info().tcp_nat_type.clone(),
            network_name: self.observation.network_name().to_string(),
            auth_mode: self.identity.meta().mode.clone(),
            credential_expiry: self.identity.meta().cred_expiry,
            config_updated_at: self.identity.meta().config_at,
            encryption: self.identity.meta().encryption.clone(),
            last_heartbeat: self.control.last_beat(),
            control_connected: self.control.state(),
            last_error: self.fault.shown().to_string(),
            app_version: self.config.self_version.clone(),
            update_state: self.update.phase().as_str().to_string(),
            update_version: self
                .update
                .declaration
                .as_ref()
                .map(|declaration| declaration.version.clone())
                .unwrap_or_default(),
            update_notes: self
                .update
                .declaration
                .as_ref()
                .map(|declaration| declaration.notes.clone())
                .unwrap_or_default(),
            update_error: self.update.error().to_string(),
            autostart_supported: autostart::SUPPORTED,
            autostart_enabled: self.autostart.on(),
            autostart_error: self.autostart.error().to_string(),
        };
        if let Some(core) = self.core.as_ref() {
            snapshot.core_pid = core.pid;
            snapshot.core_started_at = core.started_unix;
        }
        if let Some(client) = self.identity.config() {
            snapshot.server_url = client.server_url.clone();
            snapshot.hostname_set = client.hostname.clone();
            if !client.hostname.trim().is_empty() {
                snapshot.hostname = client.hostname.clone();
            }
        }
        if snapshot.last_error.is_empty() && !self.log_error.is_empty() {
            snapshot.last_error = self.log_error.clone();
        }
        snapshot
    }
}
