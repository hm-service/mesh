# 客户端

## 本地状态

安装根和数据根的路径及更新文件见[安装目录布局](updates.md#安装目录布局)。数据根无法创建时启动失败。

| 数据根下的路径 | 内容 |
| --- | --- |
| `config/client.json` | `{server_url, hostname, created_at}`。文件存在表示设备已配置 |
| `config/client.key` | 32 字节 Ed25519 seed，身份用于控制面请求签名 |
| `config/secure.key` | 32 字节 X25519 固定私钥，供正式节点使用 |
| `config/credential.json` | `{id, secret, expires_at?, protect?}`。`expires_at` 取自交付响应，仅用于展示，core 自行判断凭据有效期 |
| `config/config.toml` | 控制面下发的 EasyTier 配置，按磁盘原文计算[配置摘要](server.md#配置摘要) |
| `config/ui.json` | 本地面板入口，含临时令牌 |
| `log/client.log` | core 输出与客户端事件，高、低水位分别为 `4 MB` 和 `2 MB` |
| `instance.lock` | 对数据根的单实例互斥 |

密钥的编码和权限见[本地密钥](../security.md#本地密钥)。

`server_url` 确定当前身份代次。更换控制面时先停 core，删除此前的 `config.toml` 与 `credential.json`，再原子写入新的 `client.json`。删除失败则本次保存失败。仅修改设备名时沿用配置和凭据，由[期望规格](#配置应用)决定进程替换。

## 启动与心跳

### 首次配置与恢复

1. 没有 `client.json` 时显示设置入口及本机公钥。公钥首次读取时生成并写入 `client.key`，由管理员在控制面登记。
2. 保存控制面地址及设备名时只持久化本地设置，然后调度首轮心跳。
3. 已有设置的启动与首次连接均先请求[心跳](device-api.md)，使用已保存的配置或应用本次响应。凭据节点须先取得可用凭据才能启动 core。

本地配置应用失败时保留设备身份，后续心跳继续推进恢复。心跳与 core 重启分别持有调度期限，任一侧失败均不阻断另一侧。

### 心跳调度

正常心跳间隔为 `30 s`。首次连接与周期心跳共用处理路径。切换控制面或重连后，旧代次的响应丢弃，不修改本地状态。

| 结果 | 客户端处理 |
| --- | --- |
| 成功 | 按响应应用配置、凭据与更新声明。客户端包及启动器流程见[发布与自动更新](updates.md) |
| `401`，响应 `Date` 表明本机时钟偏差超过 `300 s` | 降级，提示校准本机时间，按连接退避重试 |
| 其余 `401` | 降级，提示通过管理面核实公钥绑定，按连接退避重试 |
| `5xx` 等连接失败 | 保留身份与配置，按控制面失败策略重试 |

认证失败时保留本地身份与文件。下一次心跳通过后恢复控制面连接状态。

### 凭据确认

| 本机状态 | 请求中的 `credentialId` |
| --- | --- |
| 正式节点 | 空串 |
| 本地已写入凭据，core 尚未确认加载 | 空串 |
| 本地没有凭据 | `none` |
| core 已确认加载本地这张凭据 | 凭据 id |

收到[封装凭据](device-api.md#凭据封装)后，先解封，再持久化，随后按新身份重启 core。控制面将已加载的 id 视为切换确认，写盘本身不触发确认。

## core 进程管理

### 启动参数

core 从客户端二进制所在槽查找，固定使用该目录下的绝对路径。启动命令为 `easytier-core --config-file <dir>/config.toml --rpc-portal <addr> --hostname <name>`，工作目录设为数据根。管理节点的相对路径 `config/credentials.toml` 也落在数据根。

`--hostname` 使用设置中的设备名。RPC 默认每代 core 选择空闲的回环端口。设置 `MESH_RPC_PORTAL` 时使用其地址，设置 `MESH_RPC_WHITELIST` 时追加 `--rpc-portal-whitelist`。stdout 与 stderr 按行合并至客户端日志。

### 节点身份

| 配置中的判据 | 启动方式 |
| --- | --- |
| `[network_identity]` 中含非空 `network_secret` | 正式节点。追加 `--secure-mode`，通过 `ET_LOCAL_PRIVATE_KEY` 传入 `secure.key` 的私钥 |
| 配置合法，其余情况 | 凭据节点。通过 `ET_CREDENTIAL` 传入 `credential.json` 的私钥。无凭据时等待心跳 |
| 配置解析失败 | 记录错误，暂停配置应用。控制面也拒绝签发 |

身份判定只读取 `[network_identity]`。两类私钥使用环境变量传递。`--credential` 会覆盖 `network_secret`。签发节点必须保持正式节点身份，其可信列表才能被其他节点接受。

### 配置应用

运行规格由身份代次、TOML 摘要、设备名、认证方式和凭据 id 构成。配置同步、改名、凭据轮换及更换控制面均按期望规格驱动。

1. 比较下发配置与磁盘原文。原文变化时先停旧 core，再以临时文件和改名原子替换配置。原文相同则保留磁盘文件。
2. 期望规格与运行规格一致时沿用现有进程。其余情况停止现有进程后按期望规格启动。新旧 core 不能并行占用同一虚拟地址。
3. core 在 `25 s` 内通过 RPC `ShowNodeInfo` 返回本节点信息才视为就绪。停止、写入或启动失败时进入错误状态，保留已经提交的本地配置，后续心跳继续协调。若磁盘摘要已更新，服务端无需重发相同正文。

### 监督与停止

core 自行退出后按 `30 s` 固定间隔重拉。一轮最多尝试 10 次，连续失败后暂停 10 分钟，再进入下一轮。运行满 `60 s` 视为本轮启动稳定。日志记录退出、重拉和暂停原因。

主动停止时，Linux 先发 `SIGTERM`，Windows 先执行 `taskkill /PID <pid> /T`。软停止命令失败时立即强制终止。命令成功时最多等 `5 s`，超时再强制终止，最后等 `3 s` 确认退出。

### 状态推导

| 条件，按优先级排列 | `status` |
| --- | --- |
| 有确定的本地状态、配置写入或 core 启动错误 | `error` |
| 无本地设置 | `unconfigured` |
| 尚无心跳结果，也没有待重拉的 core | `connecting` |
| 心跳成功且 core 就绪 | `online` |
| 其余情况 | `degraded` |

错误行优先显示确定失败，其次显示最近一次降级原因。两面恢复后清空。

### 运行状态查询

客户端通过裸 TCP 与 protobuf 调用 core 的 `PeerManageRpc`（`ListPeer`、`ListRoute`、`ShowNodeInfo`）。每次查询建立短连接，按 `total_pieces` 组装分片。线格式见 `client/crates/etrpc/src/wire.rs`。

心跳观测从回环 RPC 采集，`ListPeer` 非空或 `ListRoute` 包含本机之外的路由时，`runtime.reachable=true`。至少一项查询成功且均无对应条目时为 `false`。两项查询均失败或无 RPC 地址时省略该字段。两次查询各限制 `500 ms`，由心跳线程处理，不产生 mesh 探测流量。

## 本地面板与托盘

`client/frontend` 使用 pnpm、Vue 3、vue-router、Vite 与 TypeScript。`pnpm build` 生成 `frontend/dist`，由 `include_dir!` 嵌入客户端并通过回环服务提供。面板的访问控制见[安全机制](../security.md#客户端面板)。

五个板块各有路径，前缀为 `/admin`；`/admin` 与未知路径改写为 `/admin/network`。使用 history 路由而非 hash：回环服务把非资源路径回给 `index.html`（带扩展名的缺失资源返回 `404`），路径可直接刷新，也可从书签进入。每次页面加载（含 SPA 路由）刷新一次自启状态。

| 页面 | 路径 | 数据与刷新 |
| --- | --- | --- |
| 网络 | `/admin/network` | 本机地址、在线节点、直连与中继计数、节点与路由表。每 `1 s` 刷新快照 |
| 服务 | `/admin/service` | 展示清单及本地探测结果，每 `5 s` 读取[服务探测接口](#服务探测) |
| 日志 | `/admin/log` | 合并时间线，最多 200 行内存记录。每 `5 s`、切页或手动刷新时读取。仅在滚动到底部时跟随新日志 |
| 运行信息 | `/admin/runtime` | 身份、网络位置、内核与配置的只读快照，不含任何写入动作。每 `1 s` 刷新快照 |
| 设置 | `/admin/config` | 控制面地址、设备名、公钥、自启状态、连接状态、本地配置删除及保存。每 `1 s` 刷新快照 |

快照与服务页轮询在标签页隐藏时暂停。节点表提供 `ip`、`hostname`、`pathKind`、`path`、`pathIncomplete`、`hops`、`tunnels`、`natType`、`latencyMs`、`version` 和 `proxyCidrs`。格式化在 `frontend/src/format.ts` 统一完成。`pathKind` 为 `me`、`direct` 或 `relay`。延迟单位为毫秒，未知时取 `null`。

core 未运行时节点表为 `[]`。运行期间任一节点或路由查询失败时为 `null`，失败结果不进缓存。路径按完整 peer id 图推导。遇到缺失下一跳或环路时置 `pathIncomplete=true`，并保留已解析路径。展示时按 IPv4 归并，优先保留 `ListPeer` 中的节点，均为残留时按跳数和延迟选择。

托盘按序提供版本、本机地址、mesh 状态、TUN 状态、打开面板（`/admin/?token=…`）、打开应用目录、打开配置目录及退出。可安装更新时在顶部显示更新入口。目录入口分别打开安装根与数据根下的 `config/`，缺失时先创建。关闭浏览器不影响运行。

组件样式使用 `<style scoped>`，全局变量与重置位于 `src/styles/base.css`。界面使用系统字体，日志正文和地址使用等宽字体，数值列使用等宽数字，保留平台默认字体平滑方式。

## 开机自启

Windows 由客户端管理任务计划项 `Mesh Client`。任务在当前用户登录时以 `InteractiveToken`、`HighestAvailable` 执行，`ExecutionTimeLimit=PT0S`，目标为安装根下启动器并传入 `--data-root <数据根>`。

启动时注册，用户通过面板或托盘主动退出时注销。崩溃、关机和更新交接保留任务。注册或注销均为幂等。注册失败写日志并通过 `autostartError` 展示。状态由系统任务查询提供，设置页只读。Linux 自启由 systemd 管理，`autostartSupported=false`。

## 服务探测

清单、探测结果与在途轮次都归属控制面身份代次：重置、换绑或身份失效时一并作废并停止排期，当前身份没有清单时上报空摘要。探测只有一个调度所有者：清单摘要变化或周期到时安排一轮，更换清单时清空旧结果并将新条目标为 `probing`。轮次带身份代次与只增的轮次 id，晚到或换过清单的结果不改视图；在途期间清单再变只登记最新一轮待生效，旧轮次结果作废。周期为 `5 s`，单目标超时为 `2 s`（含解析、建连与协议），整轮预算为 `60 s`；并发上限为 `8`，同进程内跨轮次共享。

下发清单在接收侧按[服务清单](server.md#服务清单)的范围校验：分组数、条目数、字段长度或地址形式不合即整份丢弃（旧清单保留），单条不合约只丢该条；两种原因都写日志。清单为空时保留空视图与摘要，不排期也不起线程。

| 协议 | `online` | `unexpected` | `offline` |
| --- | --- | --- | --- |
| `tcp` | TCP 建连成功 | — | 建连失败或超时 |
| `a2s` | 收到来自目标的合法 A2S_INFO 应答 | — | 发送失败、超时、应答非法或对端不符 |
| `quake3` | 收到来自目标的合法 getinfo 应答 | — | 发送失败、超时、应答非法或对端不符 |
| `http` | 最终响应为 `2xx`，最多跟随 5 次重定向 | 收到非 `2xx` 响应（保留状态码） | 连接失败、TLS 错误、超时，或没有可跟随后继的最终 `3xx` |

面板从 `GET /api/services` 获取 `{hash, probedAt, intervalMs, timeoutMs, groups}`：`groups` 为 `[{category, items}]`，顺序与下发清单一致。`probedAt` 为最近一轮完成时刻（Unix 秒），尚未完成时为 `0`。`intervalMs`、`timeoutMs` 为毫秒。无清单时 `hash=""` 且 `groups=[]`。

每个 `item` 沿用[服务清单条目](server.md#服务清单)，增加 `state`，收到 HTTP 响应时增加 `statusCode`，探测成功时增加 `latencyMs`。面板按 `groups` 的顺序与组内顺序渲染，按 `action` 处理地址点击。失败原因记入日志。
