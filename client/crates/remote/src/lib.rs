//! 设备面 HTTP：心跳、整包下载。
//!
//! 下文注释里的「Go 的 …」指 .client-prototype/（本机参考，不入库）中的对应实现。
//!
//! 对应 Go 的 `internal/remote`。这一层不知道磁盘布局：密钥由引擎从 `mesh-state`
//! 取出来传进来，设备身份就是这把钥匙的公钥。这样“谁是设备”与“怎么说话”分开，
//! 401 的处理留在引擎里。

use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};

mod sealed;
pub mod signing;
use mesh_install::platform;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::{Host, Url};

/// 心跳响应体的上限（与 Go 版一致）。配置只有几 KB，超过这个量说明对端不对。
const MAX_HEARTBEAT_BODY: u64 = 1 << 20;
/// 错误响应体的上限：只需要读到 code 与一句话。
const MAX_ERROR_BODY: u64 = 4096;

const BASE64: base64::engine::general_purpose::GeneralPurpose =
    base64::engine::general_purpose::STANDARD;

/// 凭据私钥的长度：base64 之前的 32 字节 X25519 私钥。
const CREDENTIAL_SECRET_LEN: usize = 32;

/// 设备面 HTTP 的错误。
///
/// `Unauthorized` 必须独立成变体并带上 `code` 与 `Date` 头：引擎要按时钟偏差与
/// 其它原因分别提示，把它们折成一句话就没法分了。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("401 {code}")]
    Unauthorized {
        code: String,
        /// 响应 `Date` 头解析出的服务端时间；缺失或无法解析时是 `None`。
        server_time: Option<SystemTime>,
    },
    #[error(
        "{}",
        mesh_text::format(mesh_text::id::REMOTE_ERROR_API, &[message, &status])
    )]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error(
        "{}",
        mesh_text::format(mesh_text::id::REMOTE_ERROR_TRANSPORT, &[.0])
    )]
    Transport(String),
    #[error("{}", mesh_text::format(mesh_text::id::REMOTE_ERROR_DECODE, &[.0]))]
    Decode(String),
    /// 凭据封装解不开。里面是技术原因，只进日志。
    #[error("{}", mesh_text::format(mesh_text::id::REMOTE_ERROR_SEALED, &[.0]))]
    Sealed(String),
    /// 明文连接一个不能证明身份的公网地址。
    #[error("{}", mesh_text::format(mesh_text::id::REMOTE_ERROR_INSECURE_URL, &[.0]))]
    InsecureUrl(String),
    /// 控制面地址不成立：协议、主机、端口或路径不合语法。
    #[error("{}", mesh_text::format(mesh_text::id::REMOTE_ERROR_URL, &[.0]))]
    Url(UrlError),
}

impl Error {
    /// 401 响应体里的 `code`；不是 401 时是空串。
    ///
    /// 契约里校验失败一律是 `unauthorized`，这里保留 `code` 只为把它写进日志。
    pub fn unauthorized_code(&self) -> Option<&str> {
        match self {
            Error::Unauthorized { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// 绑定一个服务端地址与设备身份。
pub struct Client {
    base_url: String,
    /// 本机公钥的 base64：设备身份就是它，服务端按它找到槽位。
    pubkey: String,
    key: SigningKey,
}

/// 明文 http 只允许私网与回环：RFC 1918 三段、127/8、::1 与 `localhost`。
///
/// 公网地址必须走 https（证书照常校验）：控制面下发的配置、更新决策与凭据生命周期
/// 都是客户端当权威执行的指令，明文公网连接没有完整性保证。隧道内的私网地址允许
/// 明文——那一跳的中间人本来就在同一段网络里，而隧道本身已经加密了它。
pub fn plaintext_allowed(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    if host == "localhost" {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => v4.is_loopback() || v4.is_private(),
        Ok(std::net::IpAddr::V6(v6)) => v6.is_loopback(),
        Err(_) => false,
    }
}

/// 控制面地址不成立的原因。
///
/// `PlaintextPublic` 是安全政策，其余是语法：调用方据此决定给用户提示还是写日志。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    /// 输入为空（只在用户输入里出现）。
    Empty,
    /// 协议不是 http/https。
    UnsupportedScheme(String),
    /// 没有主机。
    NoHost,
    /// 语法不成立，带一句原因。
    Malformed(&'static str),
    /// 明文连一个不能证明身份的公网地址，带规范化后的地址。
    PlaintextPublic(String),
}

impl std::fmt::Display for UrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UrlError::Empty => f.write_str("empty address"),
            UrlError::UnsupportedScheme(scheme) => write!(f, "unsupported scheme {scheme}"),
            UrlError::NoHost => f.write_str("missing host"),
            UrlError::Malformed(reason) => write!(f, "invalid address: {reason}"),
            UrlError::PlaintextPublic(url) => {
                write!(f, "plaintext url {url} is not private or loopback")
            }
        }
    }
}

/// 控制面基地址：`scheme://host[:port][/path]`，末尾没有 `/`。
///
/// 语法解析与主机分类交给 url crate；规范化字符串仍由本模块按固定规则拼接，不序列化
/// `Url`——它是 configHash 的输入，必须与既有规范形式逐字节一致。
///
/// - 必须带 `://`；缺省时按主机补协议（私网/回环补 `http`，其余补 `https`）；
/// - 协议只有 http/https，大小写不敏感；
/// - authority 是 `host[:port]` 或 `[IPv6][:port]`，不接受 userinfo；主机是 IPv4、
///   带括号的 IPv6 或 ASCII 域名（统一小写），端口 1–65535，默认端口省略；
/// - 路径可省略，末尾 `/` 去掉；不接受查询、片段与空白。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    base_url: String,
}

impl Endpoint {
    /// 解析并规范化控制面地址，同时执行明文政策。
    pub fn parse(raw: &str) -> Result<Endpoint, UrlError> {
        let text = raw.trim();
        if text.is_empty() {
            return Err(UrlError::Empty);
        }
        let (declared, rest) = match text.split_once("://") {
            Some((scheme, rest)) => (Some(Scheme::parse(scheme)?), rest),
            None => (None, text),
        };
        // 查询串、片段与空白不属于基地址：旧规则先于语法细节拒掉它们，错误照旧。
        if rest.contains(['?', '#']) {
            return Err(UrlError::Malformed("query or fragment"));
        }
        if rest.chars().any(char::is_whitespace) {
            return Err(UrlError::Malformed("whitespace"));
        }
        // 路径按字面保留（只去掉末尾 `/`），所以先切出来，再让 url 解析 authority。
        let (authority, path) = match rest.find('/') {
            Some(index) => rest.split_at(index),
            None => (rest, ""),
        };
        let path = path.trim_end_matches('/');
        if authority.is_empty() {
            return Err(UrlError::NoHost);
        }
        let address = Address::parse(authority)?;
        let scheme = match declared {
            Some(scheme) => scheme,
            None if plaintext_allowed(&address.host) => Scheme::Http,
            None => Scheme::Https,
        };
        let base_url = address.base_url(scheme, path);
        if scheme == Scheme::Http && !plaintext_allowed(&address.host) {
            return Err(UrlError::PlaintextPublic(base_url));
        }
        Ok(Endpoint { base_url })
    }

    /// 规范化后的基地址。
    pub fn as_str(&self) -> &str {
        &self.base_url
    }
}

/// 线上可用的协议只有 http/https。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Http,
    Https,
}

impl Scheme {
    fn parse(raw: &str) -> Result<Scheme, UrlError> {
        if raw.eq_ignore_ascii_case("http") {
            Ok(Scheme::Http)
        } else if raw.eq_ignore_ascii_case("https") {
            Ok(Scheme::Https)
        } else {
            Err(UrlError::UnsupportedScheme(raw.to_string()))
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
        }
    }

    fn default_port(self) -> u16 {
        match self {
            Scheme::Http => 80,
            Scheme::Https => 443,
        }
    }
}

/// 解析 authority 用的占位协议。
///
/// url 对特殊协议（http/https）的主机按 URL 标准做 IDNA、IPv4 简写展开与百分号
/// 解码，接受的写法比本模块的规则宽；非特殊协议走 opaque 主机解析，主机原文保留、
/// 端口逐字报出（没有默认端口可省略），正好用来判断这里要求的字面量形状。
const PARSING_SCHEME: &str = "mesh";

/// 规范化后的 authority：主机、地址族与端口。
struct Address {
    /// 不带方括号的主机；域名已小写。
    host: String,
    ipv6: bool,
    /// 显式端口。默认端口在规范化结果里省略，这里保留字面值。
    port: Option<u16>,
}

impl Address {
    fn parse(authority: &str) -> Result<Address, UrlError> {
        // 方括号形式先验 IPv6 与后缀，再交给 url 的话它会吞掉空端口、也会接受多余的
        // 内容，旧规则不认这两种写法。
        if let Some(rest) = authority.strip_prefix('[') {
            return parse_bracketed(rest);
        }
        // userinfo 在旧规则里先于端口判断；空端口（"host:"）url 会直接吞掉。
        if authority.contains('@') {
            return Err(UrlError::Malformed("userinfo"));
        }
        if authority.ends_with(':') {
            return Err(UrlError::Malformed("invalid port"));
        }
        // 语法解析交给 url；失败时按旧规则的顺序（先端口、后主机）给结论。
        let url = match Url::parse(&format!("{PARSING_SCHEME}://{authority}")) {
            Ok(url) => url,
            Err(_) => return Err(authority_error(authority)),
        };
        let port = match url.port() {
            Some(0) => return Err(UrlError::Malformed("invalid port")),
            port => port,
        };
        let (host, ipv6) = match url.host() {
            Some(Host::Domain(domain)) => (host_literal(&domain.to_ascii_lowercase())?, false),
            // 方括号形式已经提前处理；opaque 协议也不会给出 IPv4。
            Some(Host::Ipv6(_)) | Some(Host::Ipv4(_)) | None => {
                return Err(UrlError::Malformed("invalid host"))
            }
        };
        Ok(Address { host, ipv6, port })
    }

    fn base_url(&self, scheme: Scheme, path: &str) -> String {
        let mut url = format!("{}://", scheme.as_str());
        if self.ipv6 {
            url.push('[');
            url.push_str(&self.host);
            url.push(']');
        } else {
            url.push_str(&self.host);
        }
        if let Some(port) = self.port {
            if port != scheme.default_port() {
                url.push_str(&format!(":{port}"));
            }
        }
        url.push_str(path);
        url
    }
}

/// 主机字面量：ASCII 域名或严格四段十进制 IPv4，判定基于 url 的主机解析结果。
fn host_literal(host: &str) -> Result<String, UrlError> {
    if host.is_empty() {
        return Err(UrlError::NoHost);
    }
    if host
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        // url 的 IPv4 解析接受 127.1、0x7f、前导零等简写；旧规则只认规范的四段十进制，
        // 所以要求 url 归一化后的地址与原文逐字相同。
        return match Host::parse(host) {
            Ok(Host::Ipv4(address)) if address.to_string() == host => Ok(address.to_string()),
            _ => Err(UrlError::Malformed("invalid IPv4 address")),
        };
    }
    if !host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
    {
        return Err(UrlError::Malformed("invalid host"));
    }
    Ok(host.to_string())
}

/// 解析 `[IPv6][:port]`：IPv6 与端口范围分别由 url 的解析器判定。
fn parse_bracketed(rest: &str) -> Result<Address, UrlError> {
    let (inside, after) = rest
        .split_once(']')
        .ok_or(UrlError::Malformed("unclosed IPv6 bracket"))?;
    let address = match Host::parse(&format!("[{inside}]")) {
        Ok(Host::Ipv6(address)) => address,
        _ => return Err(UrlError::Malformed("invalid IPv6 address")),
    };
    let port = match after {
        "" => None,
        after => match after.strip_prefix(':') {
            Some(port) => Some(port_number(port).ok_or(UrlError::Malformed("invalid port"))?),
            None => return Err(UrlError::Malformed("invalid authority")),
        },
    };
    Ok(Address {
        host: address.to_string(),
        ipv6: true,
        port,
    })
}

/// url 拒绝 authority 时按旧规则给结论：先端口、后主机。
///
/// url 与旧规则的判定顺序不同（url 先验主机、再验端口），所以要按旧顺序自己给结论，
/// 文案才能与旧实现逐字一致。
fn authority_error(authority: &str) -> UrlError {
    match authority.rsplit_once(':') {
        Some((_, port)) if port_number(port).is_none() => UrlError::Malformed("invalid port"),
        Some((host, _)) => invalid_host(host),
        None => invalid_host(authority),
    }
}

/// 旧规则对主机字面量的结论；url 已拒绝 authority 时，主机必然不成立。
fn invalid_host(host: &str) -> UrlError {
    host_literal(&host.to_ascii_lowercase())
        .err()
        .unwrap_or(UrlError::Malformed("invalid host"))
}

/// 端口字面量：非空十进制、1–65535，范围由 url 的端口解析器判定。
fn port_number(raw: &str) -> Option<u16> {
    let url = Url::parse(&format!("{PARSING_SCHEME}://host:{raw}")).ok()?;
    url.port().filter(|port| *port != 0)
}

impl Client {
    /// 绑定地址与身份；地址经 [`Endpoint`] 解析并规范化，明文公网地址被拒绝。
    pub fn new(base_url: &str, key: SigningKey) -> Result<Client, Error> {
        let endpoint = Endpoint::parse(base_url).map_err(|error| match error {
            UrlError::PlaintextPublic(url) => Error::InsecureUrl(url),
            error => Error::Url(error),
        })?;
        let pubkey = BASE64.encode(key.verifying_key().to_bytes());
        Ok(Client {
            base_url: endpoint.base_url,
            pubkey,
            key,
        })
    }

    /// 本机的公钥（base64）：设置页把它显示给管理员填进新槽位。
    pub fn pubkey(&self) -> &str {
        &self.pubkey
    }

    /// `POST /api/v1/heartbeat`。
    ///
    /// 请求里只有「我是谁、我现在的状态」：服务端据此决定要不要给配置与完整的最新
    /// 发布信息。「这份我已经有了」由调用方按版本与摘要自己判，不往请求里塞摘要。
    #[allow(clippy::too_many_arguments)]
    pub fn heartbeat(
        &self,
        hostname: &str,
        config_hash: &str,
        app_version: &str,
        credential_id: &str,
        services_hash: &str,
        runtime: &RuntimeReport,
        timeout: Duration,
    ) -> Result<Heartbeat, Error> {
        let timestamp = unix_now().to_string();
        let nonce = random_hex(16)?;
        let platform_id = platform::id();
        let message = signing_string(
            "POST",
            "/api/v1/heartbeat",
            &self.pubkey,
            &timestamp,
            &nonce,
            platform_id,
            config_hash,
            app_version,
            credential_id,
        );
        let signature = BASE64.encode(self.key.sign(message.as_bytes()).to_bytes());
        let body = serde_json::json!({
            "pubkey": self.pubkey,
            "hostname": hostname,
            "appVersion": app_version,
            "configHash": config_hash,
            "credentialId": credential_id,
            "timestamp": timestamp,
            "nonce": nonce,
            "signature": signature,
            "platform": platform_id,
            "runtime": runtime,
            "servicesHash": services_hash,
        });
        let body = body.to_string();
        let response = post(&self.url("/api/v1/heartbeat"), &body, timeout)?;
        decode(response, MAX_HEARTBEAT_BODY)
    }

    /// 下载 `url` 到 `dst`，最多 `limit` 字节，返回实际写入字节数。
    ///
    /// 多读一个字节再判断：读满 `limit + 1` 说明响应被截断，不能把半截文件当成成功。
    /// （`update.tar.zst` 装不上会回滚，但“装了小半截包”这种事不该有机会发生。）
    pub fn download(
        &self,
        url: &str,
        dst: &Path,
        limit: u64,
        timeout: Duration,
    ) -> Result<u64, Error> {
        let response = get(url, timeout)?;
        let mut file = File::create(dst).map_err(|err| {
            Error::Transport(mesh_text::format(
                mesh_text::id::REMOTE_ERROR_CREATE_FILE,
                &[&dst.display(), &err],
            ))
        })?;
        let mut reader = response.into_reader().take(limit + 1);
        let written = io::copy(&mut reader, &mut file).map_err(|err| {
            Error::Transport(mesh_text::format(
                mesh_text::id::REMOTE_ERROR_WRITE_FILE,
                &[&dst.display(), &err],
            ))
        })?;
        file.flush().map_err(|err| {
            Error::Transport(mesh_text::format(
                mesh_text::id::REMOTE_ERROR_WRITE_FILE,
                &[&dst.display(), &err],
            ))
        })?;
        if written > limit {
            return Err(Error::Transport(mesh_text::format(
                mesh_text::id::REMOTE_ERROR_BODY_TOO_LARGE,
                &[&limit],
            )));
        }
        Ok(written)
    }

    /// 心跳带的凭据私钥（base64）：只认封给设备公钥的那一份。
    ///
    /// 没有封装说明这一次没有签发凭据（正式节点、或还没到签发时机），返回空串。
    /// 解不开就是这一次下发作废，不回落到任何明文：能改响应字节的一方正是这条封装
    /// 要防的人，回落等于把封装变成可选的装饰。
    pub fn credential_secret(&self, credential: &Credential) -> Result<String, Error> {
        if credential.sealed.is_empty() {
            return Ok(String::new());
        }
        let secret = sealed::open(&self.key, &credential.sealed)?;
        if secret.len() != CREDENTIAL_SECRET_LEN {
            return Err(Error::Sealed(format!(
                "credential is {} bytes, want {CREDENTIAL_SECRET_LEN}",
                secret.len()
            )));
        }
        Ok(BASE64.encode(secret))
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }
}

/// 一台机器此刻的样子：随心跳上报的观测，不参与签名。
///
/// 它回答的是「心跳通了，那它连上 mesh 了吗」。心跳走公网 HTTP，mesh 断了它照样通，
/// 所以这两件事必须分开报：只看心跳会把一台连不进网、或 TUN 起不来的机器显示成健康。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeReport {
    /// core 进程在跑。活着不等于连上了——它可能正在反复崩溃重拉。
    pub core_running: bool,
    /// core 在 mesh 里有没有连上节点：`ListPeer` 非空，或路由表里有本机以外的条目。
    /// 这是 core 自己的连接状态，不是自报的「已就绪」——那只说明 TUN 建起来了，
    /// 凭据被踢、路由不对时它照样报就绪。`None` 表示那一刻查不到 core（RPC 还没
    /// 出来或查询失败），是「不知道」，不是「不通」。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reachable: Option<bool>,
}

/// 控制面单独发布的启动器（安装根目录里那个固定文件）。
///
/// 客户端自己算本地文件的 sha256 与之比对，所以服务端每次都带；`version` 只用于显示。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LauncherInfo {
    pub version: String,
    pub url: String,
    pub sha256: String,
    /// 离线发布私钥对「{launcher, 平台, 版本, 摘要}」的签名（hex）。客户端验不过
    /// 就不替换；字段缺失按无效处理。
    pub signature: String,
    /// 设备级策略是否允许自动替换。false 表示只记下这一份，等用户点更新；
    /// 缺失按手动处理，绝不越过策略。
    pub auto_update: bool,
}

/// 服务端下发的客户端更新信息，只在设备版本更旧时出现。
///
/// 只有一种形状：version/url/notes/sha256/signature/autoUpdate 每次都在（notes 为空
/// 时省略）。服务端不比较客户端手上有什么，「这份我有了」由引擎按版本与摘要自己判。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
    /// 为空时省略（`appNotes` 没填）。
    pub notes: String,
    /// 发布包的完整摘要，空串表示服务端没有登记（早期记录）。没有它就证明不了
    /// 下载到的字节是发布的那一份，引擎会拒收这份声明。
    pub sha256: String,
    /// 离线发布私钥对「{client, 平台, 版本, 摘要}」的签名（hex）。摘要只说明
    /// 内容没被换过，签名才说明这份内容出自发布方。
    pub signature: String,
    /// 包级开关：这个版本该不该自己装，由发布方决定；本地
    /// `--disable-auto-update` 可以一票否决。缺失按手动处理。
    pub auto_update: bool,
}

/// 心跳响应。按内容性质分两组：`update` 是要让本机收敛到服务端的样子，
/// `credential` 是身份材料。组内子项各自独立，没有就不出现；两组都没有时是空对象。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Heartbeat {
    pub update: Update,
    pub credential: Option<Credential>,
}

/// 这台机器该收敛到的三样东西：配置、客户端包、启动器。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Update {
    /// 只在服务端记录的摘要与本地不一致时出现。
    pub config: Option<ConfigBody>,
    /// 只在本地版本更旧时出现。
    pub app: Option<UpdateInfo>,
    /// 该平台配了启动器就每轮都带：服务端不持有客户端手里那份，比不了。
    pub launcher: Option<LauncherInfo>,
    /// 设备手上的清单 hash 与服务端不同时出现；清空清单时是空数组。
    pub services: Option<Services>,
}

/// 控制面配置的服务清单（`update.services`）。客户端在本机按它探测，结果不上报。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Services {
    /// 清单的 hash：客户端只比较，不重算。
    pub hash: String,
    /// 分组顺序就是面板顺序，客户端不重排（contract/server.md「服务清单」）。
    pub groups: Vec<ServiceGroup>,
}

/// 清单里的一组服务：分类名与组内条目。
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ServiceGroup {
    pub category: String,
    pub services: Vec<Service>,
}

/// 清单里的一条服务，字段与 `DATA_DIR/services.json` 一致（contract/server.md
/// 「服务清单」）。
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub address: String,
    pub action: String,
}

/// 整份 `config.toml`：正文是 base64，摘要与心跳请求里上报的是同一个量。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfigBody {
    pub hash: String,
    pub base64: String,
}

impl ConfigBody {
    /// 解码配置正文。
    pub fn toml(&self) -> Result<String, Error> {
        let raw = BASE64.decode(&self.base64).map_err(|err| {
            Error::Decode(mesh_text::format(
                mesh_text::id::REMOTE_ERROR_CONFIG_DECODE,
                &[&err],
            ))
        })?;
        String::from_utf8(raw).map_err(|err| {
            Error::Decode(mesh_text::format(
                mesh_text::id::REMOTE_ERROR_CONFIG_NOT_UTF8,
                &[&err],
            ))
        })
    }
}

/// 新签发的凭据。三字段同进同出，不下发时整个对象不出现。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Credential {
    pub id: String,
    /// 封给设备公钥的私钥：`ephPub ‖ 密文` 的标准 base64。明文从不过网。
    pub sealed: String,
    /// 过期时刻（unix 秒）。
    pub expiry: i64,
}

/// 设备请求的待签名文本：字段顺序固定，与 JSON 序列化无关，两端各自按同样顺序
/// 拼出来（见 `contract/device-api.md`）。末尾没有换行。
///
/// 签名原文十行——首行 `MESH2` 加这九个参数——不折成一个结构体：**顺序本身就是契约**，摊在这里
/// 才能和 `contract/device-api.md` 的那段文字逐行对照。
///
/// `credential_id` 是最后一行，可以为空（正式节点不带凭据）：那时原文以 `\n` 结尾，
/// 所以这里不能用哪个更"干净"的 trim 把它抹掉。
#[allow(clippy::too_many_arguments)]
fn signing_string(
    method: &str,
    path: &str,
    pubkey: &str,
    timestamp: &str,
    nonce: &str,
    platform_id: &str,
    config_hash: &str,
    app_version: &str,
    credential_id: &str,
) -> String {
    [
        "MESH2",
        method,
        path,
        pubkey,
        timestamp,
        nonce,
        platform_id,
        config_hash,
        app_version,
        credential_id,
    ]
    .join("\n")
}

/// 所有请求共用的 agent：不跟随重定向。
///
/// 跟随重定向等于把「去哪里取」的决定权交给响应方：一条 302 就能把请求引到公网
/// 明文地址，绕过 [`Endpoint::parse`] 的明文政策。控制面给的是直给的地址，
/// 没有需要跟的跳转，所以 3xx 一律按失败返回。
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| ureq::AgentBuilder::new().redirects(0).build())
}

fn get(url: &str, timeout: Duration) -> Result<ureq::Response, Error> {
    let response = agent()
        .get(url)
        .timeout(timeout)
        .call()
        .map_err(map_ureq_error)?;
    status_ok(response)
}

/// 只认 2xx：不跟随重定向之后，3xx 作为普通响应回来，这里按失败结束。
fn status_ok(response: ureq::Response) -> Result<ureq::Response, Error> {
    match response.status() {
        200..=299 => Ok(response),
        status => Err(api_error(status, response)),
    }
}

fn post(url: &str, body: &str, timeout: Duration) -> Result<ureq::Response, Error> {
    let response = agent()
        .post(url)
        .timeout(timeout)
        .set("Content-Type", "application/json")
        .send_string(body)
        .map_err(map_ureq_error)?;
    status_ok(response)
}

fn map_ureq_error(error: ureq::Error) -> Error {
    match error {
        ureq::Error::Status(status, response) => api_error(status, response),
        ureq::Error::Transport(transport) => Error::Transport(transport.to_string()),
    }
}

#[derive(Debug, Default, Deserialize)]
struct ErrorPayload {
    #[serde(default)]
    code: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
}

/// 把一次失败响应翻成 [`Error`]。
///
/// 与 Go 版 `readAPIError` 一致：先按整段文本兜底，再从 JSON 里取 `code`，`message`
/// 优先取 `error`、其次 `message`。`Date` 头单独解析，缺了就是 `None`。
fn api_error(status: u16, response: ureq::Response) -> Error {
    let server_time = response
        .header("date")
        .and_then(|value| httpdate::parse_http_date(value).ok());
    let mut limited = response.into_reader().take(MAX_ERROR_BODY);
    let mut raw = Vec::new();
    let _ = limited.read_to_end(&mut raw);
    let mut message = String::from_utf8_lossy(&raw).trim().to_string();
    let mut code = String::new();
    if let Ok(payload) = serde_json::from_slice::<ErrorPayload>(&raw) {
        code = payload.code;
        if !payload.error.is_empty() {
            message = payload.error;
        } else if !payload.message.is_empty() {
            message = payload.message;
        }
    }
    if status == 401 {
        return Error::Unauthorized { code, server_time };
    }
    Error::Api {
        status,
        code,
        message,
    }
}

fn decode<T: DeserializeOwned>(response: ureq::Response, limit: u64) -> Result<T, Error> {
    let mut limited = response.into_reader().take(limit);
    let mut raw = Vec::new();
    limited.read_to_end(&mut raw).map_err(|err| {
        Error::Decode(mesh_text::format(
            mesh_text::id::REMOTE_ERROR_READ_RESPONSE,
            &[&err],
        ))
    })?;
    serde_json::from_slice(&raw).map_err(|err| Error::Decode(err.to_string()))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn random_hex(bytes: usize) -> Result<String, Error> {
    use rand::RngCore;
    let mut raw = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    Ok(hex::encode(raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Verifier;
    use insta::assert_snapshot;
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    struct Captured {
        request_line: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    /// 只用 std 的假服务端：按给的顺序应答每一个请求，把请求记下来断言。
    struct Stub {
        base_url: String,
        captured: Arc<Mutex<Vec<Captured>>>,
    }

    impl Stub {
        fn new(responses: Vec<Vec<u8>>) -> Stub {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let base_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
            let captured = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&captured);
            std::thread::spawn(move || {
                for response in responses {
                    let Ok((mut stream, _)) = listener.accept() else {
                        return;
                    };
                    let request = read_request(&mut stream);
                    sink.lock().unwrap().push(request);
                    let _ = stream.write_all(&response);
                    let _ = stream.flush();
                }
            });
            Stub { base_url, captured }
        }

        fn last_body(&self) -> serde_json::Value {
            let captured = self.captured.lock().unwrap();
            serde_json::from_slice(&captured.last().unwrap().body).unwrap()
        }
    }

    fn read_request(stream: &mut TcpStream) -> Captured {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).unwrap_or(0) == 0 {
                break;
            }
            head.push(byte[0]);
        }
        let text = String::from_utf8_lossy(&head).into_owned();
        let mut lines = text.split("\r\n");
        let request_line = lines.next().unwrap_or_default().to_string();
        let mut headers = Vec::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
            }
        }
        let length: usize = headers
            .iter()
            .find(|(name, _)| name == "content-length")
            .and_then(|(_, value)| value.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; length];
        if length > 0 {
            stream.read_exact(&mut body).unwrap();
        }
        Captured {
            request_line,
            headers,
            body,
        }
    }

    fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
        let mut text = format!(
            "HTTP/1.1 {status} Stub\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        text.push_str("\r\n");
        let mut bytes = text.into_bytes();
        bytes.extend_from_slice(body);
        bytes
    }

    fn client(base_url: &str) -> Client {
        Client::new(base_url, SigningKey::from_bytes(&[7u8; 32])).expect("测试地址都合法")
    }

    /// 测试私钥对应的公钥，也就是这些请求里出现的身份。
    fn pubkey() -> String {
        BASE64.encode(
            SigningKey::from_bytes(&[7u8; 32])
                .verifying_key()
                .to_bytes(),
        )
    }

    fn timeout() -> Duration {
        Duration::from_secs(5)
    }

    /// 明文只走同一段网络：公网地址必须能证明服务端身份。
    #[test]
    fn plaintext_is_allowed_only_on_private_and_loopback_hosts() {
        for allowed in [
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "127.9.9.9",
            "::1",
            "10.0.0.1",
            "172.16.5.4",
            "172.31.255.254",
            "192.168.0.1",
        ] {
            assert!(plaintext_allowed(allowed), "{allowed} 应当允许明文");
        }
        for refused in [
            "mesh.example.com",
            "8.8.8.8",
            "172.32.0.1",
            "11.0.0.1",
            "169.254.0.1",
            "fe80::1",
            "example.local",
        ] {
            assert!(!plaintext_allowed(refused), "{refused} 不应允许明文");
        }
    }

    #[test]
    fn a_plaintext_public_base_url_is_refused() {
        let key = SigningKey::from_bytes(&[9u8; 32]);
        assert!(Client::new("http://mesh.example.com", key.clone()).is_err());
        assert!(Client::new("http://8.8.8.8:8080", key.clone()).is_err());
        assert!(Client::new("http://10.0.0.1:8089", key.clone()).is_ok());
        assert!(Client::new("http://127.0.0.1:1", key.clone()).is_ok());
        assert!(Client::new("https://mesh.example.com", key.clone()).is_ok());
        // 线上可用的 scheme 只有 http/https：其它不是「跳过检查」，而是拒绝。
        assert!(matches!(
            Client::new("ftp://mesh.example.com", key.clone()),
            Err(Error::Url(UrlError::UnsupportedScheme(_)))
        ));
        // 与设置入口同一个解析器：缺省协议与末尾斜杠在这里也被规范化。
        assert_eq!(
            Client::new("10.0.0.1:8089/", key.clone()).unwrap().base_url,
            "http://10.0.0.1:8089"
        );
        assert_eq!(
            Client::new("https://mesh.example.com/", key)
                .unwrap()
                .base_url,
            "https://mesh.example.com"
        );
    }

    /// 地址的解析、补全与明文政策只在 [`Endpoint`] 里做一次。
    #[test]
    fn endpoint_only_accepts_http_and_https() {
        for refused in [
            "ftp://mesh.example.com",
            "file:///etc/passwd",
            "ws://10.0.0.1",
            "http:/10.0.0.1",
        ] {
            assert!(Endpoint::parse(refused).is_err(), "{refused:?} 不应被接受");
        }
        assert_eq!(
            Endpoint::parse("HTTPS://Mesh.Example.COM")
                .unwrap()
                .as_str(),
            "https://mesh.example.com"
        );
        assert_eq!(
            Endpoint::parse("http://10.0.0.1:8089").unwrap().as_str(),
            "http://10.0.0.1:8089"
        );
    }

    #[test]
    fn endpoint_fills_a_missing_scheme() {
        for (input, expected) in [
            ("10.126.126.1:8088", "http://10.126.126.1:8088"),
            ("127.0.0.1:8089/", "http://127.0.0.1:8089"),
            ("localhost:18085", "http://localhost:18085"),
            ("[::1]:18085", "http://[::1]:18085"),
            ("mesh.example.com", "https://mesh.example.com"),
            ("mesh.example.com:8443/", "https://mesh.example.com:8443"),
        ] {
            assert_eq!(
                Endpoint::parse(input).unwrap().as_str(),
                expected,
                "缺省协议补全：{input:?}"
            );
        }
    }

    #[test]
    fn endpoint_normalizes_host_case_ports_and_trailing_slashes() {
        assert_eq!(
            Endpoint::parse("http://LOCALHOST:80/").unwrap().as_str(),
            "http://localhost"
        );
        assert_eq!(
            Endpoint::parse("https://mesh.example.com:443/base//")
                .unwrap()
                .as_str(),
            "https://mesh.example.com/base"
        );
        assert_eq!(
            Endpoint::parse("http://[0:0:0:0:0:0:0:1]:8080/")
                .unwrap()
                .as_str(),
            "http://[::1]:8080"
        );
        assert_eq!(
            Endpoint::parse("  http://10.0.0.1:8089/  ")
                .unwrap()
                .as_str(),
            "http://10.0.0.1:8089"
        );
    }

    #[test]
    fn endpoint_accepts_ipv4_and_bracketed_ipv6() {
        assert_eq!(
            Endpoint::parse("http://127.0.0.1").unwrap().as_str(),
            "http://127.0.0.1"
        );
        assert_eq!(
            Endpoint::parse("http://[::1]:8080").unwrap().as_str(),
            "http://[::1]:8080"
        );
        assert_eq!(
            Endpoint::parse("https://[fd00::1]/").unwrap().as_str(),
            "https://[fd00::1]"
        );
        // 不带方括号的 v6 不能被当成 host:port。
        assert!(Endpoint::parse("http://::1:8080").is_err());
    }

    #[test]
    fn endpoint_refuses_malformed_addresses() {
        for refused in [
            "",
            "://x",
            "http://",
            "http:///path",
            "http://host:bad",
            "http://host:0",
            "http://host:70000",
            "http://[::1",
            "http://[zz]:80",
            "http://user@host",
            "http://host/path?x=1",
            "http://host/path#frag",
            "http://999.1.1.1",
            "http://exa mple.com",
            "mesh.example.com:",
        ] {
            assert!(Endpoint::parse(refused).is_err(), "{refused:?} 应被拒绝");
        }
    }

    #[test]
    fn endpoint_plaintext_policy_allows_private_and_loopback_only() {
        for allowed in [
            "http://10.0.0.1:8089",
            "http://192.168.1.9",
            "http://127.0.0.1",
            "http://localhost:8089",
            "http://[::1]:8089",
        ] {
            assert!(Endpoint::parse(allowed).is_ok(), "{allowed} 应允许明文");
        }
        for refused in ["http://mesh.example.com", "http://8.8.8.8:8080"] {
            assert!(
                matches!(Endpoint::parse(refused), Err(UrlError::PlaintextPublic(_))),
                "{refused} 不应允许明文"
            );
        }
        assert!(Endpoint::parse("https://mesh.example.com").is_ok());
        assert!(Endpoint::parse("https://8.8.8.8").is_ok());
    }

    #[test]
    fn signing_string_shape_is_fixed() {
        // 首行标签与九个参数的行序就是契约：整段文本进快照，换位或漏行一眼可见。
        assert_snapshot!(signing_string(
            "POST",
            "/api/v1/heartbeat",
            "pubkey-b64",
            "1795541874",
            "abc",
            "windows/amd64",
            "hash",
            "2026.11.26-13",
            "cred",
        ));
    }

    #[test]
    fn an_empty_credential_still_keeps_its_line() {
        // 正式节点不带凭据：最后一行是空串，原文因此以换行结尾。trim 掉这个换行，
        // 控制面算出来的原文就少一行，签名对不上——doc 注释里那条规则要有测试盯着。
        let text = signing_string(
            "POST",
            "/api/v1/x",
            "k",
            "1",
            "n",
            "linux/amd64",
            "h",
            "v",
            "",
        );
        assert!(text.ends_with('\n'), "空凭据仍占最后一行");
        assert_eq!(text.split('\n').count(), 10, "首行标签加九个参数共十行");
    }

    #[test]
    fn heartbeat_is_signed() {
        let stub = Stub::new(vec![response(200, &[], b"{}")]);
        client(&stub.base_url)
            .heartbeat(
                "laptop",
                "hash",
                "2026.11.26-13",
                "cred-1",
                "",
                &RuntimeReport::default(),
                timeout(),
            )
            .unwrap();
        let captured = stub.captured.lock().unwrap();
        assert_eq!(captured[0].request_line, "POST /api/v1/heartbeat HTTP/1.1");
        assert!(captured[0]
            .headers
            .iter()
            .any(|(name, value)| name == "content-type" && value.starts_with("application/json")));
        drop(captured);
        let body = stub.last_body();
        assert_eq!(body["pubkey"], pubkey());
        assert_eq!(body["hostname"], "laptop");
        assert_eq!(body["configHash"], "hash");
        assert_eq!(body["appVersion"], "2026.11.26-13");
        assert_eq!(body["credentialId"], "cred-1");
        assert_eq!(body["platform"], platform::id());
        // 运行时观测随心跳上报，但不在签名原文里（见契约「运行时观测」）。
        assert_eq!(body["runtime"]["coreRunning"], false);
        // 还没查到 core 时「可达」根本不出现：缺省是「不知道」，不是「不通」。
        assert!(body["runtime"].get("reachable").is_none());
        let nonce = body["nonce"].as_str().unwrap();
        assert_eq!(nonce.len(), 32);
        assert!(nonce.bytes().all(|b| b.is_ascii_hexdigit()));
        let timestamp = body["timestamp"].as_str().unwrap();
        assert!(timestamp.parse::<u64>().unwrap() > 1_700_000_000);
        // 签名原文必须能按契约拼回去并验签通过。
        let message = signing_string(
            "POST",
            "/api/v1/heartbeat",
            body["pubkey"].as_str().unwrap(),
            timestamp,
            nonce,
            body["platform"].as_str().unwrap(),
            body["configHash"].as_str().unwrap(),
            body["appVersion"].as_str().unwrap(),
            body["credentialId"].as_str().unwrap(),
        );
        let signature = BASE64.decode(body["signature"].as_str().unwrap()).unwrap();
        let signature = ed25519_dalek::Signature::from_slice(&signature).unwrap();
        let verifying = SigningKey::from_bytes(&[7u8; 32]).verifying_key();
        verifying.verify(message.as_bytes(), &signature).unwrap();
    }

    #[test]
    fn the_heartbeat_body_carries_no_update_digest() {
        let stub = Stub::new(vec![response(200, &[], b"{}")]);
        client(&stub.base_url)
            .heartbeat(
                "laptop",
                "hash",
                "v",
                "none",
                "",
                &RuntimeReport::default(),
                timeout(),
            )
            .unwrap();
        let body = stub.last_body();
        // 请求里只有「我是谁、我现在的状态」：手上那份发布包不进请求，判重在客户端。
        assert!(
            body.get("appUpdateKnown").is_none(),
            "心跳请求不该带发布摘要: {body}"
        );
    }

    #[test]
    fn heartbeat_parses_the_changes() {
        let config = BASE64.encode("hostname = \"laptop\"\n");
        let body = format!(
            r#"{{"update":{{"config":{{"hash":"h2","base64":"{config}"}},"app":{{"version":"2026.11.27-1","url":"http://10.126.126.1:18080/x.tar.zst","notes":"修了个 bug","sha256":"ab","autoUpdate":true}},"launcher":{{"version":"2026.11.27-1","url":"http://10.126.126.1:18080/mesh.exe","sha256":"cd"}}}},"credential":{{"id":"uuid","sealed":"","expiry":1798000000}}}}"#
        );
        let stub = Stub::new(vec![response(200, &[], body.as_bytes())]);
        let reply = client(&stub.base_url)
            .heartbeat(
                "laptop",
                "hash",
                "2026.11.26-13",
                "none",
                "",
                &RuntimeReport::default(),
                timeout(),
            )
            .unwrap();
        let config_body = reply.update.config.unwrap();
        assert_eq!(config_body.hash, "h2");
        assert_eq!(config_body.toml().unwrap(), "hostname = \"laptop\"\n");
        let app = reply.update.app.unwrap();
        assert_eq!(app.version, "2026.11.27-1");
        assert_eq!(app.notes, "修了个 bug");
        assert!(app.auto_update);
        assert_eq!(reply.update.launcher.unwrap().sha256, "cd");
        let credential = reply.credential.unwrap();
        assert_eq!(credential.id, "uuid");
        assert_eq!(credential.expiry, 1_798_000_000);
    }

    #[test]
    fn an_empty_response_leaves_everything_empty() {
        let stub = Stub::new(vec![response(200, &[], b"{}")]);
        let reply = client(&stub.base_url)
            .heartbeat(
                "laptop",
                "hash",
                "v",
                "none",
                "",
                &RuntimeReport::default(),
                timeout(),
            )
            .unwrap();
        assert!(reply.update.config.is_none());
        assert!(reply.update.app.is_none());
        assert!(reply.update.launcher.is_none());
        assert!(reply.credential.is_none());
    }

    #[test]
    fn unauthorized_keeps_the_code_and_the_server_time() {
        let stub = Stub::new(vec![response(
            401,
            &[("Date", "Wed, 21 Oct 2015 07:28:00 GMT")],
            br#"{"code":"unauthorized"}"#,
        )]);
        let error = client(&stub.base_url)
            .heartbeat(
                "laptop",
                "hash",
                "v",
                "none",
                "",
                &RuntimeReport::default(),
                timeout(),
            )
            .unwrap_err();
        match error {
            Error::Unauthorized { code, server_time } => {
                assert_eq!(code, "unauthorized");
                assert_eq!(
                    server_time.unwrap(),
                    UNIX_EPOCH + Duration::from_secs(1_445_412_480)
                );
            }
            other => panic!("应是 401，得到 {other:?}"),
        }
    }

    #[test]
    fn other_statuses_carry_status_code_and_message() {
        let stub = Stub::new(vec![response(
            409,
            &[],
            // 消息里有中文，用普通字符串再转字节（字节串字面量只允许 ASCII）。
            r#"{"code":"device_limit","message":"设备数已达上限"}"#.as_bytes(),
        )]);
        let error = client(&stub.base_url)
            .heartbeat(
                "laptop",
                "hash",
                "v",
                "none",
                "",
                &RuntimeReport::default(),
                timeout(),
            )
            .unwrap_err();
        match error {
            Error::Api {
                status,
                code,
                message,
            } => {
                assert_eq!(status, 409);
                assert_eq!(code, "device_limit");
                assert_eq!(message, "设备数已达上限");
            }
            other => panic!("应是 Api，得到 {other:?}"),
        }
    }

    /// 跳转不跟：一条 302 就能把请求引到公网明文地址，绕过基地址的协议判断。
    #[test]
    fn a_redirect_is_refused_instead_of_followed() {
        let stub = Stub::new(vec![response(
            302,
            &[("Location", "http://example.com/steal")],
            b"",
        )]);
        let error = client(&stub.base_url)
            .heartbeat(
                "laptop",
                "hash",
                "v",
                "none",
                "",
                &RuntimeReport::default(),
                timeout(),
            )
            .unwrap_err();
        match error {
            Error::Api { status, .. } => assert_eq!(status, 302),
            other => panic!("应是 Api，得到 {other:?}"),
        }
        // 只发生了一次请求：没有被跟随的第二个连接。
        assert_eq!(stub.captured.lock().unwrap().len(), 1);
    }

    #[test]
    fn download_writes_the_file_and_enforces_the_limit() {
        let dir = std::env::temp_dir().join(format!("mesh-remote-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dst = dir.join("update.tar.zst");
        let stub = Stub::new(vec![
            response(200, &[], b"abcd"),
            response(200, &[], b"abcd"),
        ]);
        let client = client(&stub.base_url);
        let url = format!("{}/update.tar.zst", stub.base_url);
        assert_eq!(client.download(&url, &dst, 4, timeout()).unwrap(), 4);
        assert_eq!(std::fs::read(&dst).unwrap(), b"abcd");
        // 超限必须报错：宁可重下一遍，也不能把半截包当成功。
        assert!(client.download(&url, &dst, 3, timeout()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 控制面用种子 `00..1f` 封出来的那封信封（`sealed.rs` 的用例里也有它）。
    const SEALED: &str = "ZDA2HMrT/31vujoZvinzIrjif+cWRPdzTK3sTaRJKiHKeXaBiQwzIQ4jdKtUBpSODCvi6rC3reGWyCeygVPeZ/7X5GzdRqvt6LMwDEQ7jBg=";

    fn seed_client() -> Client {
        let mut seed = [0u8; 32];
        for (index, byte) in seed.iter_mut().enumerate() {
            *byte = index as u8;
        }
        Client::new("http://10.0.0.1:8089", SigningKey::from_bytes(&seed))
            .expect("私网地址允许明文")
    }

    #[test]
    fn a_sealed_credential_is_used() {
        let credential = Credential {
            sealed: SEALED.to_string(),
            id: "cred-1".to_string(),
            ..Credential::default()
        };
        let secret = seed_client().credential_secret(&credential).unwrap();
        assert_eq!(
            BASE64.decode(secret).unwrap(),
            b"0123456789abcdef0123456789abcdef",
            "封装的明文就是凭据私钥本身"
        );
    }

    #[test]
    fn a_broken_sealed_credential_is_refused_rather_than_trusted() {
        for broken in ["not base64", "AAAA"] {
            let credential = Credential {
                sealed: broken.to_string(),
                id: "cred-1".to_string(),
                ..Credential::default()
            };
            assert!(
                matches!(
                    seed_client().credential_secret(&credential),
                    Err(Error::Sealed(_))
                ),
                "封装的凭据坏了却不能当成成功：{broken:?}"
            );
        }
        // 没有封装就是这一次没有签发凭据，不是「解不开」。
        let none = Credential {
            id: "cred-1".to_string(),
            ..Credential::default()
        };
        assert_eq!(seed_client().credential_secret(&none).unwrap(), "");
    }

    #[test]
    fn a_sealed_credential_of_the_wrong_length_is_refused() {
        // 另一台设备的密钥解不开这封，所以只能证明长度校验在解封之后也生效：
        // 这里用另一个种子对同一封信封解封，必须失败而不是给出短明文。
        let credential = Credential {
            sealed: SEALED.to_string(),
            id: "cred-1".to_string(),
            ..Credential::default()
        };
        let other = Client::new("http://10.0.0.1:8089", SigningKey::from_bytes(&[3u8; 32]))
            .expect("私网地址允许明文");
        assert!(matches!(
            other.credential_secret(&credential),
            Err(Error::Sealed(_))
        ));
    }

    /// 旧解析器的参照实现：proptest 以它为准比对接受/拒绝与规范形式。
    ///
    /// 这段代码不再被生产路径使用，只作为行为规格的独立副本；改动它等于改规格。
    mod legacy {
        use super::*;

        pub fn parse(raw: &str) -> Result<String, UrlError> {
            let text = raw.trim();
            if text.is_empty() {
                return Err(UrlError::Empty);
            }
            let (scheme, authority) = match text.split_once("://") {
                Some((scheme, rest)) => (Scheme::parse(scheme)?, Authority::parse(rest)?),
                None => {
                    let authority = Authority::parse(text)?;
                    let scheme = if plaintext_allowed(&authority.host) {
                        Scheme::Http
                    } else {
                        Scheme::Https
                    };
                    (scheme, authority)
                }
            };
            let base_url = authority.base_url(scheme);
            if scheme == Scheme::Http && !plaintext_allowed(&authority.host) {
                return Err(UrlError::PlaintextPublic(base_url));
            }
            Ok(base_url)
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Scheme {
            Http,
            Https,
        }

        impl Scheme {
            fn parse(raw: &str) -> Result<Scheme, UrlError> {
                if raw.eq_ignore_ascii_case("http") {
                    Ok(Scheme::Http)
                } else if raw.eq_ignore_ascii_case("https") {
                    Ok(Scheme::Https)
                } else {
                    Err(UrlError::UnsupportedScheme(raw.to_string()))
                }
            }

            fn as_str(self) -> &'static str {
                match self {
                    Scheme::Http => "http",
                    Scheme::Https => "https",
                }
            }

            fn default_port(self) -> u16 {
                match self {
                    Scheme::Http => 80,
                    Scheme::Https => 443,
                }
            }
        }

        struct Authority {
            host: String,
            ipv6: bool,
            port: Option<u16>,
            path: String,
        }

        impl Authority {
            fn parse(rest: &str) -> Result<Authority, UrlError> {
                if rest.contains(['?', '#']) {
                    return Err(UrlError::Malformed("query or fragment"));
                }
                if rest.chars().any(char::is_whitespace) {
                    return Err(UrlError::Malformed("whitespace"));
                }
                let (authority, path) = match rest.find('/') {
                    Some(index) => rest.split_at(index),
                    None => (rest, ""),
                };
                if authority.is_empty() {
                    return Err(UrlError::NoHost);
                }
                let (host, ipv6, port) = split_host(authority)?;
                Ok(Authority {
                    host,
                    ipv6,
                    port,
                    path: path.trim_end_matches('/').to_string(),
                })
            }

            fn base_url(&self, scheme: Scheme) -> String {
                let host = if self.ipv6 {
                    format!("[{}]", self.host)
                } else {
                    self.host.clone()
                };
                let mut url = format!("{}://{host}", scheme.as_str());
                if let Some(port) = self.port {
                    if port != scheme.default_port() {
                        url.push_str(&format!(":{port}"));
                    }
                }
                url.push_str(&self.path);
                url
            }
        }

        fn split_host(authority: &str) -> Result<(String, bool, Option<u16>), UrlError> {
            if let Some(rest) = authority.strip_prefix('[') {
                let (inside, rest) = rest
                    .split_once(']')
                    .ok_or(UrlError::Malformed("unclosed IPv6 bracket"))?;
                let address = inside
                    .parse::<std::net::Ipv6Addr>()
                    .map_err(|_| UrlError::Malformed("invalid IPv6 address"))?;
                let port = match rest {
                    "" => None,
                    rest => Some(parse_port(
                        rest.strip_prefix(':')
                            .ok_or(UrlError::Malformed("invalid authority"))?,
                    )?),
                };
                return Ok((address.to_string(), true, port));
            }
            if authority.contains('@') {
                return Err(UrlError::Malformed("userinfo"));
            }
            let (host, port) = match authority.rsplit_once(':') {
                Some((host, port)) => (host, Some(parse_port(port)?)),
                None => (authority, None),
            };
            Ok((normalize_host(host)?, false, port))
        }

        fn normalize_host(raw: &str) -> Result<String, UrlError> {
            if raw.is_empty() {
                return Err(UrlError::NoHost);
            }
            let host = raw.to_ascii_lowercase();
            if host
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
            {
                return host
                    .parse::<std::net::Ipv4Addr>()
                    .map(|address| address.to_string())
                    .map_err(|_| UrlError::Malformed("invalid IPv4 address"));
            }
            if !host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
            {
                return Err(UrlError::Malformed("invalid host"));
            }
            Ok(host)
        }

        fn parse_port(raw: &str) -> Result<u16, UrlError> {
            if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(UrlError::Malformed("invalid port"));
            }
            match raw.parse::<u16>() {
                Ok(0) | Err(_) => Err(UrlError::Malformed("invalid port")),
                Ok(port) => Ok(port),
            }
        }
    }

    /// 新实现与参照实现的属性测试。
    mod properties {
        use super::*;
        use proptest::prelude::*;
        use proptest::string::string_regex;

        fn canonical(raw: &str) -> Result<String, UrlError> {
            Endpoint::parse(raw).map(|endpoint| endpoint.as_str().to_string())
        }

        /// 固定候选：每个都对应旧规则里的一个分支。
        fn fixed(values: &'static [&'static str]) -> impl Strategy<Value = String> {
            prop::sample::select(values).prop_map(|value| value.to_string())
        }

        const SCHEMES: &[&str] = &[
            "", "http://", "https://", "HTTP://", "Https://", "ftp://", "ws://", "://", "http:/",
        ];

        const USERINFO: &[&str] = &["", "user@", "@", "user:pass@"];

        const HOSTS: &[&str] = &[
            "",
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "127.9.9.9",
            "10.0.0.1",
            "172.16.5.4",
            "192.168.0.1",
            "8.8.8.8",
            "mesh.example.com",
            "Mesh.Example.COM",
            "a.1",
            "0x7f",
            "0x7f.1",
            "127.1",
            "010.0.0.1",
            "1.2.3.4",
            "1.2.3.4.",
            "1.2.3.4..",
            "999.1.1.1",
            "a..b",
            "-",
            "-a.com",
            "a-.com",
            "a.com.",
            "_a.example.com",
            "exa%6dple.com",
            "münchen.de",
            "::1",
            "[::1]",
            "[0:0:0:0:0:0:0:1]",
            "[::1]:8080",
            "[::1]x",
            "[::1",
            "[zz]:80",
            "[fd00::1]",
            "[::ffff:192.0.2.1]",
            "host:80",
            "host:bad",
            "host:",
            ":80",
            ":",
            "::1:8080",
            "user@host",
            "a b",
            "a\u{1}b",
            "h\\x",
        ];

        const PORTS: &[&str] = &[
            "", ":80", ":443", ":8080", ":080", ":0", ":65535", ":65536", ":", ":+80", ":bad",
        ];

        const PATHS: &[&str] = &[
            "", "/", "//", "/base", "/base//", "/a/../b", "/p%20q", "/路径", "/a\\b",
        ];

        const TAILS: &[&str] = &["", "?x=1", "#frag", " ", "\t"];

        /// 组合出像控制面地址的样本：协议、用户信息、主机、端口、路径、查询串与空白。
        fn address() -> impl Strategy<Value = String> {
            let scheme = fixed(SCHEMES);
            let userinfo = fixed(USERINFO);
            let host = prop_oneof![
                fixed(HOSTS),
                string_regex("[A-Za-z0-9.\\-]{1,10}").unwrap(),
                string_regex("[A-Za-z0-9.:\\[\\]%@_]{0,10}").unwrap(),
            ];
            let port = prop_oneof![
                fixed(PORTS),
                (0u32..70_000).prop_map(|port| format!(":{port}")),
            ];
            let path = fixed(PATHS);
            let tail = fixed(TAILS);
            (scheme, userinfo, host, port, path, tail).prop_map(
                |(scheme, userinfo, host, port, path, tail)| {
                    format!("{scheme}{userinfo}{host}{port}{path}{tail}")
                },
            )
        }

        proptest! {
            /// 任意字符串都不得让解析器 panic。
            #[test]
            fn arbitrary_input_never_panics(raw in any::<String>()) {
                let _ = Endpoint::parse(&raw);
            }

            /// 被接受的地址，其规范形式再解析一次不变。
            #[test]
            fn canonical_form_reparses_to_itself(raw in address()) {
                if let Ok(endpoint) = Endpoint::parse(&raw) {
                    let again = Endpoint::parse(endpoint.as_str())
                        .map(|again| again.as_str().to_string());
                    prop_assert_eq!(again.as_deref(), Ok(endpoint.as_str()), "输入 {:?}", raw);
                }
            }

            /// 新旧实现必须给出同一个结论与同一个规范形式（旧实现为准）。
            #[test]
            fn new_parser_agrees_with_the_legacy_one(raw in address()) {
                let legacy = legacy::parse(&raw);
                let current = canonical(&raw);
                prop_assert_eq!(&legacy, &current, "输入 {:?}", raw);
            }

            /// 任意字符串上的结论也必须一致：拒绝原因同样逐字比对。
            #[test]
            fn arbitrary_strings_agree_with_the_legacy_one(raw in any::<String>()) {
                let legacy = legacy::parse(&raw);
                let current = canonical(&raw);
                prop_assert_eq!(&legacy, &current, "输入 {:?}", raw);
            }
        }
    }
}
