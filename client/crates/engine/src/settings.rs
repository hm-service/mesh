//! 设置页的两个动作：保存设置、删除本地配置。
//!
//! 没有「注册」这一步：设备身份就是本机的 Ed25519 公钥，管理员把它填进控制面的
//! 「新建设备」，之后每一次签名心跳本身就是登记。保存设置因此只写本地，
//! 控制面认不认这把钥匙由心跳结果反映到面板上。

use crate::clock;
use crate::run::Engine;
use mesh_remote as remote;
use mesh_state::ClientConfig;

/// 设置页提交的表单（字段名与前端一致，线上是 camelCase）。
#[derive(Debug, Clone, Default)]
pub struct SettingsInput {
    pub server_url: String,
    pub hostname: String,
}

impl Engine {
    /// 处理设置页提交：写本地配置，由心跳去连。
    ///
    /// 保存只落本地：地址与设备名是这台机器的属性，控制面那边不保存它们，也就没有
    /// 需要先获得同意的写。控制面认不认这把钥匙由心跳结果显示在面板上，一次 401
    /// 不该把用户拦在设置页：他能做的只有去控制台把公钥填进槽位，而那时面板上正
    /// 好写着原因。
    pub(crate) fn save_settings(&mut self, input: SettingsInput) -> Result<(), String> {
        let current = self.store.load_client().map_err(|err| err.to_string())?;
        let config = configured(&input.server_url, &input.hostname, current.as_ref())?;
        self.bind(config, current.as_ref())?;
        self.logf(
            "app",
            mesh_text::get(mesh_text::id::ENGINE_LOG_SETTINGS_SAVED),
        );
        Ok(())
    }

    /// 把身份写盘并交给事件循环。
    ///
    /// 换代次（控制面地址或设备 id 变了）时先确认旧数据面停下，再让旧一代的
    /// `config.toml` 与 `credential.json` 从可读位置消失，最后原子写入新
    /// `client.json`：任何中断点之后，本地只可能读到旧一代、空、或新一代，不会出现
    /// 「新身份配旧配置」。删除或停止失败就是这次保存失败——宁可让用户重试，也不留
    /// 一代混合数据，更不留一个还在旧网络上跑着的进程。
    fn bind(
        &mut self,
        config: ClientConfig,
        previous: Option<&ClientConfig>,
    ) -> Result<(), String> {
        if generation_changed(previous, &config) {
            // 停旧数据面是换绑的第一步：下面删的是「下一次启动读哪份配置」，
            // 不是「已经连着旧网络的那个进程」。停不掉就整个换绑失败，旧一代原样留着。
            self.stop_core()?;
            self.identity.discard(&self.store)?;
            // 旧一代的发布声明与授权随旧一代一起作废：客户端包与启动器都在其中。
            self.withdraw_releases();
            // 服务清单、探测结果与在途探测同属旧一代身份：一起失效，并停止排期。
            // 同一控制面只改设备名不走这里（`generation_changed` 为假）。
            self.control.identity_changed();
        }
        self.identity.save(&self.store, config)?;
        self.observation.stopped();
        self.fault.clear();
        self.rebind();
        // 设备名、身份或凭据变了就是另一份规格：这里统一换进程，不再单开一条改名路径。
        self.ensure_core_or_report();
        Ok(())
    }

    /// 删除本地配置：控制面地址、设备名、下发的配置与凭据一起清掉，回到首次设置。
    ///
    /// 本机公钥不受影响，控制台上的槽位也不受影响——重新填一次地址就能再连上。
    pub(crate) fn reset_config(&mut self) -> Result<(), String> {
        self.stop_core()?;
        self.identity.clear(&self.store)?;
        self.identity.discard(&self.store)?;
        self.withdraw_releases();
        self.observation.reset();
        self.fault.clear();
        self.reload_identity();
        self.logf(
            "app",
            mesh_text::get(mesh_text::id::ENGINE_LOG_LOCAL_CONFIG_DELETED),
        );
        Ok(())
    }
}

/// 把一份设置合成本地配置：规范化地址、留空设备名（表示用本机主机名）、
/// 保留第一次生效的时刻。
///
/// 设置页与启动时的命令行覆盖共用这一条规则，两边不再各写一份。
pub(crate) fn configured(
    server_url: &str,
    hostname: &str,
    previous: Option<&ClientConfig>,
) -> Result<ClientConfig, String> {
    let server_url = normalize_server_url(server_url)?;
    // created_at 是这份配置第一次生效的时刻，之后的每次保存不改它。
    let created_at = previous
        .map(|previous| previous.created_at)
        .filter(|at| *at != 0)
        .unwrap_or_else(clock::unix_now);
    Ok(ClientConfig {
        server_url,
        // 留空表示用本机主机名，不把当前主机名固化进配置。
        hostname: hostname.trim().to_string(),
        created_at,
    })
}

/// 换代次：控制面地址变了，或磁盘上没有可续用的上一代身份。
///
/// 凭据与配置都属于一个控制面，换地址就必须把两者一起作废——否则新控制面会拿到
/// 上一个控制面签的凭据去连一个与它无关的网络。没有 `client.json` 时也算一次
/// 换代：那说明磁盘上剩下的 `config.toml` 与 `credential.json` 不属于任何一代，
/// 是上一次删除只完成了一半、或人工留下的；新身份不能继承它们。
pub(crate) fn generation_changed(previous: Option<&ClientConfig>, next: &ClientConfig) -> bool {
    match previous {
        Some(previous) => previous.server_url != next.server_url,
        None => true,
    }
}

/// 服务端地址的解析、补全与明文政策都在 mesh-remote 的 [`remote::Endpoint`] 里；
/// 这里只把解析结论翻成设置页的提示。
fn normalize_server_url(raw: &str) -> Result<String, String> {
    remote::Endpoint::parse(raw)
        .map(|endpoint| endpoint.as_str().to_string())
        .map_err(server_url_error)
}

/// 解析器给出结论，这里只把它翻成设置页的提示。
fn server_url_error(error: remote::UrlError) -> String {
    match error {
        remote::UrlError::Empty => {
            mesh_text::get(mesh_text::id::ENGINE_TEXT_SERVER_URL_REQUIRED).to_string()
        }
        remote::UrlError::UnsupportedScheme(_) => {
            mesh_text::get(mesh_text::id::ENGINE_TEXT_SERVER_URL_SCHEME).to_string()
        }
        remote::UrlError::NoHost => {
            mesh_text::get(mesh_text::id::ENGINE_TEXT_SERVER_URL_NO_HOST).to_string()
        }
        remote::UrlError::Malformed(_) => {
            mesh_text::get(mesh_text::id::ENGINE_TEXT_SERVER_URL_INVALID).to_string()
        }
        remote::UrlError::PlaintextPublic(url) => {
            mesh_text::format(mesh_text::id::ENGINE_TEXT_SERVER_URL_INSECURE, &[&url])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_url_gets_a_scheme_and_no_trailing_slash() {
        // 私网与回环补 http：那些地址本来就在同一段网络里。
        assert_eq!(
            normalize_server_url(" 10.126.126.1:8088/ ").unwrap(),
            "http://10.126.126.1:8088"
        );
        assert_eq!(
            normalize_server_url("192.168.1.9:8088").unwrap(),
            "http://192.168.1.9:8088"
        );
        assert_eq!(
            normalize_server_url("localhost:18085").unwrap(),
            "http://localhost:18085"
        );
        // 公网地址补 https，明文一律拒绝。
        assert_eq!(
            normalize_server_url("mesh.example.com").unwrap(),
            "https://mesh.example.com"
        );
        assert_eq!(
            normalize_server_url("https://mesh.example.com/").unwrap(),
            "https://mesh.example.com"
        );
        assert!(normalize_server_url("http://mesh.example.com").is_err());
        assert!(normalize_server_url("http://8.8.8.8:8080").is_err());
        assert!(normalize_server_url("").is_err());
        assert!(normalize_server_url("ftp://x").is_err());
        assert!(normalize_server_url("http://").is_err());
    }

    /// 设置入口不自己解析：对同一输入，它与 remote 的解析器结论一致。
    #[test]
    fn server_url_verdicts_come_from_the_remote_parser() {
        for input in [
            " 10.126.126.1:8088/ ",
            "192.168.1.9:8088",
            "localhost:18085",
            "[::1]:18085",
            "mesh.example.com",
            "https://mesh.example.com/",
            "http://mesh.example.com",
            "http://8.8.8.8:8080",
            "ftp://x",
            "",
            "http://",
            "http://host:bad",
        ] {
            assert_eq!(
                normalize_server_url(input).ok(),
                remote::Endpoint::parse(input)
                    .ok()
                    .map(|endpoint| endpoint.as_str().to_string()),
                "设置入口必须与 remote 解析器同结论：{input:?}"
            );
        }
    }

    #[test]
    fn server_url_errors_are_presented_for_user_input() {
        use mesh_text::id;
        assert_eq!(
            normalize_server_url("").unwrap_err(),
            mesh_text::get(id::ENGINE_TEXT_SERVER_URL_REQUIRED)
        );
        assert_eq!(
            normalize_server_url("ftp://x").unwrap_err(),
            mesh_text::get(id::ENGINE_TEXT_SERVER_URL_SCHEME)
        );
        assert_eq!(
            normalize_server_url("http://").unwrap_err(),
            mesh_text::get(id::ENGINE_TEXT_SERVER_URL_NO_HOST)
        );
        assert_eq!(
            normalize_server_url("http://host:bad").unwrap_err(),
            mesh_text::get(id::ENGINE_TEXT_SERVER_URL_INVALID)
        );
        assert_eq!(
            normalize_server_url("http://mesh.example.com").unwrap_err(),
            mesh_text::format(
                id::ENGINE_TEXT_SERVER_URL_INSECURE,
                &[&"http://mesh.example.com"]
            )
        );
    }
}
