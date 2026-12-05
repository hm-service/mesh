//! 与控制面对齐：配置应用、401 分类、凭据落盘与上报。
//!
//! 一次连接与一轮心跳不再分开：请求由 [`crate::run`] 的心跳线程发出，响应统一由
//! `Engine::on_beat` 处理，这里只保留“拿到响应之后怎么改本地状态”的判断。身份本身
//! 归 [`crate::identity`]：这里只调用它的事务，不自己读写文件。

use crate::clock;
use crate::run::{config_digest, Engine};
use mesh_remote as remote;
use mesh_state::ClientConfig;
use std::net::SocketAddr;

/// 没有凭据时 core 不起：下一轮心跳拿到就会重试。
pub(crate) fn no_credential() -> String {
    mesh_text::get(mesh_text::id::ENGINE_TEXT_NO_CREDENTIAL).to_string()
}

/// 时钟偏差上限：与服务端校验签名的时间窗一致（契约 1.3：`|now-ts| <= 300` 秒）。
const CLOCK_SKEW_LIMIT_SECONDS: i64 = 300;

impl Engine {
    /// 应用一份配置。
    ///
    /// 文件内容不同才重写（先停旧进程，再原子写）。换不换进程由调用方的
    /// `ensure_core_or_report` 按规格决定：这里是写事实，不是收敛点，所以不自己
    /// 再算一遍规格。服务端给的 `configHash` 不参与判断：字节相同就是同一份配置，
    /// 摘要算法换过也不必让已经跑对的设备抖一下。
    pub(crate) fn apply_locked(&mut self, config: &ClientConfig, toml: &str) -> Result<(), String> {
        self.identity.adopt(config.clone());
        if self.store.read_config().ok().flatten().as_deref() != Some(toml) {
            // 换配置只能换进程：先停旧的，再原子写，最后由规格比较启动。
            self.stop_core()?;
            self.store.write_config(toml).map_err(|err| {
                mesh_text::format(mesh_text::id::ENGINE_TEXT_WRITE_CONFIG_FAILED, &[&err])
            })?;
            // 配置换了，认证方式、加密算法与修改时间都可能变。
            self.refresh_identity();
            self.observation.stopped();
            self.logf(
                "app",
                &mesh_text::format(
                    mesh_text::id::ENGINE_LOG_CONFIG_APPLIED,
                    &[&short_hash(&config_digest(toml))],
                ),
            );
        }
        Ok(())
    }

    /// 应用心跳带回来的配置。
    ///
    /// 只有响应确实带配置正文时才走这里（入口条件在 `Engine::on_beat`）：服务端只在
    /// 上报的哈希对不上时才下发，所以这里不必再比一次。
    pub(crate) fn apply_remote(&mut self, body: &remote::ConfigBody) {
        let toml = match body.toml() {
            Ok(toml) => toml,
            Err(err) => {
                self.logf(
                    "app",
                    &mesh_text::format(mesh_text::id::ENGINE_TEXT_CONFIG_DECODE_FAILED, &[&err]),
                );
                return;
            }
        };
        let Some(config) = self.identity.config().cloned() else {
            return;
        };
        if let Err(err) = self.apply_locked(&config, &toml) {
            // 不记“这份 hash 永久失败”：写配置失败往往是瞬时的（杀软扫描、备份占用、
            // rename 撞上 Access is denied），永久放弃只会让设备静默停在旧配置上。
            self.fault.block(&err);
            self.logf("app", &err);
        }
    }

    /// 处理 401：解释原因，不改本地任何状态。
    ///
    /// 设备身份就是本机那把钥匙，401 说明控制面不认它——槽位没建、换了钥匙、或者
    /// 设备被删了。这三种都只能去控制面看：客户端自己猜不出来，也不该拿本地状态去
    /// 试错，所以这里只把原因报出来，由控制面失败退避继续重试。
    ///
    /// 唯一需要分辨的是时钟偏差：本机时间跑偏会让所有签名落在时间窗之外，那时提示
    /// 去对时比提示「钥匙不被接受」有用得多。
    pub(crate) fn report_auth_rejected(&mut self, err: &remote::Error) {
        if let remote::Error::Unauthorized {
            server_time: Some(server_time),
            ..
        } = err
        {
            let skew = clock::skew_seconds(*server_time);
            if skew.abs() > CLOCK_SKEW_LIMIT_SECONDS {
                let msg = mesh_text::format(mesh_text::id::ENGINE_TEXT_CLOCK_SKEW, &[&skew]);
                self.logf("app", &msg);
                self.fault.note(&msg);
                return;
            }
        }
        let detail = match err.unauthorized_code() {
            Some(code) if !code.is_empty() => format!("401 {code}"),
            _ => "401".to_string(),
        };
        let msg = mesh_text::format(mesh_text::id::ENGINE_TEXT_KEY_REJECTED, &[&detail]);
        self.logf("app", &msg);
        self.fault.note(&msg);
    }

    /// 上报给控制面的凭据 id：只有 core 确认加载过的那张才算「设备在用」。
    pub(crate) fn credential_id(&self) -> String {
        self.identity
            .credential_id(&self.store, self.confirmed_auth())
    }

    /// 把心跳带来的凭据落盘，返回是否真的换了。
    ///
    /// 服务端只在签发的那一刻带私钥，其余时候只有 id；同 id 的重复下发直接忽略。
    /// 落盘之后不需要在这里重启 core：`ensure_core` 会看到凭据 id 变了，换进程。
    ///
    /// 私钥优先取封装的那一份（[remote::Client::credential_secret]）：解不开就这一
    /// 轮作废，不写盘、不回落到明文字段，下一轮心跳会再封一份。
    pub(crate) fn save_credential(
        &mut self,
        api: &remote::Client,
        issued: &remote::Credential,
    ) -> bool {
        if issued.id.is_empty() {
            return false;
        }
        let secret = match api.credential_secret(issued) {
            Ok(secret) => secret,
            Err(err) => {
                let msg =
                    mesh_text::format(mesh_text::id::ENGINE_LOG_SAVE_CREDENTIAL_FAILED, &[&err]);
                self.logf("app", &msg);
                self.fault.note(&msg);
                return false;
            }
        };
        if secret.is_empty() {
            return false;
        }
        if let Ok(Some(current)) = self.store.load_credential() {
            if current.id == issued.id {
                return false;
            }
        }
        let credential = mesh_state::Credential {
            id: issued.id.clone(),
            secret,
            expires_at: issued.expiry,
            protect: String::new(),
        };
        if let Err(err) = self.store.save_credential(&credential) {
            let msg = mesh_text::format(mesh_text::id::ENGINE_LOG_SAVE_CREDENTIAL_FAILED, &[&err]);
            self.logf("app", &msg);
            self.fault.note(&msg);
            return false;
        }
        self.refresh_identity();
        true
    }
}

/// core 的 RPC 监听地址：默认在 loopback 上挑一个空闲端口；`MESH_RPC_PORTAL` 指定时
/// 用它，供控制面从容器或另一台机器调用。
pub(crate) fn rpc_listen_addr() -> Result<SocketAddr, String> {
    let configured = std::env::var("MESH_RPC_PORTAL")
        .map(|value| value.trim().to_string())
        .ok()
        .filter(|value| !value.is_empty());
    match configured {
        Some(value) => value
            .parse::<SocketAddr>()
            // 解析不了就报错：这个端口能签发凭据，静默换成随机端口会让控制面的转发
            // 打到一个没人监听的地址上，表现成“签发一直超时”。
            .map_err(|err| {
                let shown = format!("{value:?}");
                mesh_text::format(
                    mesh_text::id::ENGINE_TEXT_RPC_PORTAL_INVALID,
                    &[&shown, &err],
                )
            }),
        None => Ok(mesh_etrpc::free_loopback_addr()),
    }
}

/// `MESH_RPC_WHITELIST`：非空时收窄 rpc portal 的来源。
pub(crate) fn rpc_whitelist() -> Option<String> {
    std::env::var("MESH_RPC_WHITELIST")
        .map(|value| value.trim().to_string())
        .ok()
        .filter(|value| !value.is_empty())
}

pub(crate) fn short_hash(hash: &str) -> String {
    if hash.len() <= 12 {
        hash.to_string()
    } else {
        hash[..12].to_string()
    }
}
