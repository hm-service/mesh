//! 本机身份：`client.json`、下发的 `config.toml` 提示字段、凭据与面板摘要。
//!
//! 权威来源是磁盘；这里保存内存副本，只经这几个事务改变：`reload`（读）、`adopt`
//! （采纳已经在盘上的配置）、`save`（写）、`clear`（回到首次设置）、`discard`（作废
//! 上一代控制面下发的配置与凭据）。`refresh` 重算派生字段。其它模块只能通过方法读，
//! 不能直接改这份身份。

use mesh_state::hints::{parse_hints, ConfigHints};
use mesh_state::{ClientConfig, Store};

/// `authMode` 的两个取值（面板与目录用同一组字面量）。
const AUTH_FORMAL: &str = "formal";
const AUTH_CREDENTIAL: &str = "credential";
/// 「本地没有凭据」的显式声明；空串留给正式节点（服务端据此不签发）。
const NO_CREDENTIAL_ID: &str = "none";

/// core 的认证方式：与 `config.toml` 里有没有 `network_secret` 一一对应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuthMode {
    Formal,
    Credential(String),
}

/// 面板要的身份摘要（认证方式、凭据过期、配置时间、加密算法）。
#[derive(Debug, Clone, Default)]
pub(crate) struct IdentityMeta {
    pub(crate) mode: String,
    pub(crate) cred_expiry: i64,
    pub(crate) config_at: i64,
    pub(crate) encryption: String,
}

/// 读 `client.json` 的三种结论。
pub(crate) enum Loaded {
    Failed(String),
    Missing,
    Configured(ClientConfig),
}

/// 本机凭据的实际状态。
///
/// 「磁盘上有私钥」不等于「core 已经加载并确认它」：控制面把上报的 id 当作
/// 「设备正在用这张」的证据，确认之后才撤销旧的。把两者混成一个回退判断，
/// 一次写盘就等于宣称 core 已经跑在新凭据上，旧凭据会被提前撤销（F8）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CredentialState {
    /// 正式节点：用 `config/secure.key`，不参与凭据签发。
    Formal,
    /// 本地没有凭据。
    Missing,
    /// 磁盘上有，但这一代 core 还没确认加载它（没起来、起不来或正在重启）。
    Held,
    /// core 已确认用这张凭据启动。
    Loaded(String),
}

impl CredentialState {
    /// 上报给控制面的 id。
    ///
    /// 只有 core 确认加载过的那张才算「设备在用」。持有但未确认时上报空串：
    /// 控制面对空串既不确认也不签发，正好是这一刻该做的事——既不能因为一份刚
    /// 写盘的私钥就去撤销 core 还在用的旧凭据，也不该在设备已经拿到凭据时再签一张。
    /// 正式节点同样报空串：它用 `network_secret` 认证，报 `none` 只会让服务端每轮
    /// 签一张用不上的。
    fn reported_id(&self) -> String {
        match self {
            CredentialState::Formal | CredentialState::Held => String::new(),
            CredentialState::Missing => NO_CREDENTIAL_ID.to_string(),
            CredentialState::Loaded(id) => id.clone(),
        }
    }
}

/// 本机身份的全部可变状态。字段私有：身份只能经本模块的事务改变。
#[derive(Default)]
pub(crate) struct Identity {
    /// `client.json` 的内容；`None` 表示还没有绑定控制面。
    config: Option<ClientConfig>,
    /// 最近一次读到的 `config.toml` 提示字段。
    hints: ConfigHints,
    /// 面板用的身份摘要。
    meta: IdentityMeta,
}

impl Identity {
    /// 启动时的第一份身份：`startup::prepare` 已经把命令行覆盖项落过盘。
    pub(crate) fn new(config: Option<ClientConfig>, store: &Store) -> Identity {
        let mut identity = Identity {
            config,
            ..Identity::default()
        };
        identity.refresh(store);
        identity
    }

    pub(crate) fn config(&self) -> Option<&ClientConfig> {
        self.config.as_ref()
    }

    pub(crate) fn hints(&self) -> &ConfigHints {
        &self.hints
    }

    pub(crate) fn meta(&self) -> &IdentityMeta {
        &self.meta
    }

    /// 正式节点：用本地私钥，不需要凭据。
    pub(crate) fn formal(&self) -> bool {
        self.hints.formal()
    }

    /// 实际使用的设备名：配置为空时用本机主机名。
    pub(crate) fn hostname(&self, local: &str) -> String {
        match self.config.as_ref() {
            Some(config) if !config.hostname.trim().is_empty() => {
                config.hostname.trim().to_string()
            }
            _ => local.to_string(),
        }
    }

    /// 从磁盘读一次 `client.json`，不改变已有状态。
    pub(crate) fn read(store: &Store) -> Loaded {
        match store.load_client() {
            Err(err) => Loaded::Failed(err.to_string()),
            Ok(None) => Loaded::Missing,
            Ok(Some(config)) => Loaded::Configured(config),
        }
    }

    /// 重新装载：`config` 跟着磁盘上的结论走。
    pub(crate) fn reload(&mut self, store: &Store) -> Loaded {
        let loaded = Identity::read(store);
        self.config = match &loaded {
            Loaded::Configured(config) => Some(config.clone()),
            Loaded::Failed(_) | Loaded::Missing => None,
        };
        loaded
    }

    /// 采纳一份已经在盘上的配置（心跳带回来的地址与设备名）。
    pub(crate) fn adopt(&mut self, config: ClientConfig) {
        self.config = Some(config);
    }

    /// 保存一份配置：写盘、采纳、重算摘要。
    pub(crate) fn save(&mut self, store: &Store, config: ClientConfig) -> Result<(), String> {
        store.save_client(&config).map_err(|err| {
            mesh_text::format(mesh_text::id::ENGINE_TEXT_SAVE_SETTINGS_FAILED, &[&err])
        })?;
        self.config = Some(config);
        self.refresh(store);
        Ok(())
    }

    /// 回到首次设置：删掉 `client.json`。
    pub(crate) fn clear(&mut self, store: &Store) -> Result<(), String> {
        store.remove_client().map_err(|err| {
            mesh_text::format(mesh_text::id::ENGINE_TEXT_DELETE_CONFIG_FAILED, &[&err])
        })?;
        self.config = None;
        self.refresh(store);
        Ok(())
    }

    /// 作废这一代控制面下发的配置与凭据：下一份身份读不到它们。
    pub(crate) fn discard(&mut self, store: &Store) -> Result<(), String> {
        store.remove_config().map_err(|err| {
            mesh_text::format(mesh_text::id::ENGINE_TEXT_DELETE_CONFIG_FAILED, &[&err])
        })?;
        store.remove_credential().map_err(|err| {
            mesh_text::format(
                mesh_text::id::ENGINE_TEXT_REMOVE_OLD_CREDENTIAL_FAILED,
                &[&err],
            )
        })?;
        self.refresh(store);
        Ok(())
    }

    /// 重读磁盘上的 `config.toml` 与 `credential.json`，重算身份摘要与提示字段。
    ///
    /// 只在启动与状态真的变化之后调用：这里会读文件与 stat，不能挂在快照轮询上。
    pub(crate) fn refresh(&mut self, store: &Store) {
        let hints = match store.read_config() {
            Ok(Some(toml)) => parse_hints(&toml),
            _ => ConfigHints::default(),
        };
        let mut meta = IdentityMeta {
            encryption: hints.encryption.clone(),
            ..IdentityMeta::default()
        };
        if hints.formal() {
            meta.mode = AUTH_FORMAL.to_string();
        }
        if let Ok(metadata) = std::fs::metadata(store.config_path()) {
            if let Ok(modified) = metadata.modified() {
                meta.config_at = modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_secs() as i64)
                    .unwrap_or(0);
            }
        }
        // 凭据是正式节点用不上的东西：本地就算还留着一张，也不能把认证方式说成凭据。
        if meta.mode.is_empty() {
            if let Ok(Some(credential)) = store.load_credential() {
                meta.mode = AUTH_CREDENTIAL.to_string();
                meta.cred_expiry = credential.expires_at;
            }
        }
        self.hints = hints;
        self.meta = meta;
    }

    /// 本机凭据状态：磁盘事实与 core 事实各取一次，不缓存。
    ///
    /// `confirmed` 是 core 实际加载的那张身份（就绪之后的实例规格），它是唯一的
    /// 「已确认」来源；磁盘上有只说明「拿到了」（F8）。
    pub(crate) fn credential_state(
        &self,
        store: &Store,
        confirmed: Option<&AuthMode>,
    ) -> CredentialState {
        if self.formal() {
            return CredentialState::Formal;
        }
        if let Some(AuthMode::Credential(id)) = confirmed {
            return CredentialState::Loaded(id.clone());
        }
        match store.load_credential() {
            Ok(Some(_)) => CredentialState::Held,
            _ => CredentialState::Missing,
        }
    }

    /// 上报给控制面的凭据 id（见 [`CredentialState::reported_id`]）。
    pub(crate) fn credential_id(&self, store: &Store, confirmed: Option<&AuthMode>) -> String {
        self.credential_state(store, confirmed).reported_id()
    }
}
