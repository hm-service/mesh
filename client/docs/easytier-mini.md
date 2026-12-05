# EasyTier mini 内核

客户端的公开 Windows 与 Linux 包使用 EasyTier mini。上游提交由 [upstream.txt](../easytier/upstream.txt) 固定，补丁由 [mini.patch](../easytier/mini.patch) 维护。负责签发凭据的种子使用完整版 core。

## 启动入口

mini 使用本地 TOML 启动。客户端传入的参数和环境变量见[节点身份](../../docs/contract/client.md#节点身份)。mini 接受 `--config-file`、`--config` 和 `-c`，支持 `--hostname`、`--secure-mode` 与 `--rpc-portal`。未指定 RPC 端点时使用 `127.0.0.1:15888`。

密钥入口为 `ET_LOCAL_PRIVATE_KEY` 和 `ET_CREDENTIAL`，参数解析拒绝 `--local-private-key` 与 `--credential`。mini 也不接受 `--rpc-portal-whitelist`。部署时为 mini 配置 RPC 端点地址，保留回环访问边界。

### 配置装载与身份

EasyTier 在装载有效 TOML 时确定网络身份。`[network_identity]` 存在、其中 `network_secret` 缺省或为空，且 `secure_mode.enabled=true` 时，装载器构造凭据身份。其余情况使用正式节点身份。装载后修改 secure mode 不会重新推导身份。

1. 读取 TOML 原文，首次装载以取得已有的密钥选项。
2. `ET_CREDENTIAL` 优先提供私钥。未提供凭据且指定 `--secure-mode` 时，优先采用 `ET_LOCAL_PRIVATE_KEY`，缺省则沿用配置中的密钥选项。
3. 需要注入时替换内存 TOML 中的 `[secure_mode]` 段，并重新装载，使身份判定、密钥规范化和公钥派生由上游实现完成。
4. 以 `--hostname` 覆盖已装载配置中的主机名，再启动本地实例和只读管理 RPC。

## 功能与限制

| 保留能力 | Cargo 特性与用途 |
| --- | --- |
| 虚拟网卡与路由监控 | `tun`、`proxy-cidr-monitor`。`tun` 同时引入 `linux-netlink` 和 `smoltcp` 依赖 |
| UDP/TCP 隧道与穿透 | `tcp-hole-punch` 提供 TCP 穿透 |
| 认证加密 | `easytier/aes-gcm` 与 `easytier-core/chacha20` |
| 运维观测 | `management-rpc` 提供节点及路由查询，`logging` 供客户端采集日志 |
| 包代理与 Windows 广播 | `icmp-proxy` 启用 `easytier-core/proxy-packet`，Windows 的 UDP 广播中继依赖此模块 |

`proxy-cidr-monitor` 与虚拟网卡初始化配套。mini 关闭 IPv4 DHCP、完整的 smoltcp 子网代理栈和 EasyTier Web 客户端。地址及配置由 Mesh 控制面分配。依赖树仍包含 `smoltcp`，因为 `tun` 会用到它。

| 部署限制 | 影响 |
| --- | --- |
| `ReadOnlyApiRpcServer` | 支持状态查询，无法担任凭据签发节点 |
| 无 `dns-resolver` | DNS TXT/SRV 发现不可用，`txt:` 类型的 STUN 地址无法展开。普通主机名仍走系统解析 |
| 精简传输与服务 | 公开配置使用 `udp://`、`tcp://`。QUIC、KCP、WebSocket、WireGuard、FakeTCP、SOCKS5、UPnP、Magic DNS、VPN Portal 等完整版特性不在此构建中 |

## 构建与验证

本机 Windows 构建在 Mesh 根目录执行 `.\build\easytier.ps1`。脚本根据锁定提交应用补丁，使用 `cargo build --profile mini -p easytier-mini` 编译，将产物放到 `dist/runtime/windows-amd64/easytier-core.exe`。`PROTOC`、`VC_LTL` 和 `YY_THUNKS` 需指向本机依赖，由脚本补充默认路径。补丁会影响依赖解析，构建允许更新上游锁文件。

CI 使用[同一上游声明与补丁](../../.github/workflows/build-minimal-easytier-linux.yml)，另构建 Linux musl 产物。调整上游版本时先更新 `upstream.txt`，在干净的上游树中应用补丁并验证补丁可正向应用。对于已打补丁的工作树，可用反向 `git apply --check` 区分已应用与上下文不匹配。

产物检查包括 `--version` 输出 `easytier-mini` 的版本、`--credential` 参数被拒绝。入网检查使用独立网络和 RPC 端点，可在 `no_tun = true` 下从客户端的 `/api/dashboard` 核对节点及主机名。
