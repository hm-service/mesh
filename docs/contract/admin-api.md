# 管理面 HTTP

管理 API 仅在[管理面监听地址](server.md#监听与配置)注册。业务路径使用 `/api/admin` 前缀并校验 `Authorization: Bearer <accessToken>`，先验证签名，再验证有效期。

请求体上限为 1 MiB。需要请求体的接口只接收单个 JSON 对象，无法解码或含未声明字段时返回 `400 invalid_request`。

## 语言协商

响应文案的语言由请求头 `Accept-Language` 决定：主语言子标签 `zh` 取简体中文、`en` 取英文，`Content-Language` 写对应的 `zh-cn`、`en-us`；缺省中文。

1. 逐个语言标签比较 `q` 值，取 `q` 最大的一项；`q` 相同时取请求中靠前的一项。`q` 缺省为 `1`，`q=0` 表示不接受。
2. 标签按主语言子标签匹配：`zh-CN`、`zh-Hans-CN` 归 `zh-cn`，`en-US`、`en-GB` 归 `en-us`，`*` 取缺省中文。
3. 没有可匹配项——未带该头，或只列出不支持的语言——使用中文。

所有响应都带 `Content-Language` 与 `Vary: Accept-Language`，2xx、4xx、5xx 及静态资源一致；静态资源与控制台页面的内容本身不随语言变化。

语言影响响应里的错误说明（`detail`）：业务层只返回文案 id 与参数，HTTP 层在统一出口按协商结果渲染，`invalid_argument`、`invalid_service` 的 `detail` 因此随 `Accept-Language` 变化。设备投影中的 `configError` 是配置解析器给出的原文，不翻译。见[文案与 text id](../i18n.md)。

## 建立会话

`POST /api/auth` 接收 `{token}`。口令校验通过时返回 `200` 与 `{accessToken, expiresAt}`，其中 `expiresAt` 为 Unix 秒。口令不符返回 `401 invalid_token`，会话无效或过期时管理 API 返回 `401 unauthorized`。会话格式与失效条件见[会话](server.md#会话)。

## 设备

`{id}` 为设备的公开短标识，与 SQLite 内部主键独立。

| 方法与路径 | 请求 | 成功响应 |
| --- | --- | --- |
| `GET /api/admin/devices` | — | `200`，摘要数组 |
| `POST /api/admin/devices` | `{name, configToml, pubkey}` | `200 {id, ipv4?}` |
| `GET /api/admin/devices/{id}` | — | `200`，详情对象 |
| `PUT /api/admin/devices/{id}` | `{name, configToml, autoUpdate?}` | `200 {configHash}` |
| `DELETE /api/admin/devices/{id}` | — | `204` |
| `POST /api/admin/devices/{id}/pubkey` | `{pubkey}` | `204` |
| `POST /api/admin/devices/{id}/credential` | — | `200 {credentialId, expiresAt}` |
| `DELETE /api/admin/devices/{id}/credential` | — | `204` |

### 摘要与详情

| 字段 | 含义 |
| --- | --- |
| `id`、`name`、`hostname` | 设备标识、管理显示名、设备上报的主机名 |
| `groupId`、`position` | 分组及组内顺序 |
| `createdAt`、`lastSeenAt` | 创建与最近心跳时间，Unix 秒。`lastSeenAt=0` 表示尚未连接 |
| `status` | 最近心跳距当前不足 `90 s` 时为 `online`，其余为 `offline` |
| `configHash`、`lastConfigHash`、`configState` | 当前和最近上报的配置摘要。最近上报摘要非空且与当前值相同为 `current`，其余为 `stale` |
| `lastPlatform`、`lastAppVersion` | 最近上报的平台与客户端版本 |
| `appVersion`、`appState` | 对应平台的客户端包发布版本，无发布时 `appVersion=""`。符合[更新下发条件](updates.md#心跳下发)时为 `stale`，其余为 `current` |
| `identity`、`ipv4`、`dhcp` | 从 `configToml` 派生。身份判据见[节点身份](client.md#节点身份)。`ipv4` 是配置原文。启用 DHCP 时 core 忽略固定地址 |
| `configError?` | TOML 解析失败的原因。此时 `identity` 与 `ipv4` 为空串，`dhcp=false` |
| `autoUpdate` | 设备级更新覆盖值，见下文 |
| `runtime` | 最近一次上报的[运行时观测](device-api.md#运行时观测)，此前未上报时为 `null` |

详情在摘要基础上增加 `pubkey`、`configToml`、`lastIp` 和 `credential`。后者为最新签发凭据的 `{issuedAt, expiresAt}`，单位为 Unix 秒，无凭据时为 `null`。面板以 `issuedAt` 展示签发冷却状态。

面板分别展示控制面在线状态与 mesh 可达性。离线设备的 mesh 可达性显示为未知，详情另列 `runtime.coreRunning`。更新失败原因留在设备本地。

### 创建与编辑

设备名去除首尾空白后须非空，最长 64 字符。`configToml` 去除首尾空白后须非空，原文上限为 64 KiB，存储和下发均保留原字节。控制面接受未替换的模板占位符与重复地址，控制台负责填充模板并提示重复地址。创建设备成功时，仅在配置解析出地址时返回 `ipv4`。

`pubkey` 为设备页面提供的 Ed25519 公钥，使用 32 字节标准 base64，须能解码为有效曲线点。每个公钥只绑定一条设备记录。停用设备使用删除接口。

#### 设备级自动更新

| `PUT` 输入中的 `autoUpdate` | 效果 |
| --- | --- |
| 缺省 | 保留当前设置 |
| `null` | 跟随发布策略 |
| `true` | 自动安装 |
| `false` | 等待手动确认 |

新建设备默认跟随发布策略，创建请求只接收表中列明的字段。心跳中的布尔值由[更新策略](updates.md#心跳下发)计算。

### 换绑、删除与凭据

- **换绑公钥**。目标与当前公钥相同时保持原记录。变更时先在归属锁内确认目标未占用，再撤销全部凭据，最后提交绑定并清空主机名、最近在线时间、来源地址及其余观测。提交后旧公钥的请求返回 `401`。若外部撤销成功而提交失败，返回 `500`，旧公钥仍有效，客户端通过[心跳补签](device-api.md#凭据签发)恢复。
- **删除设备**。先撤销该设备全部凭据，再删除记录。撤销失败时设备记录保留。
- **签发与撤销**。签发响应只返回标识和到期时间，交付经设备心跳完成。撤销作用于名下全部凭据。持久化与并发边界见[凭据事务](server.md#凭据事务)。

### 设备与分组错误

| 状态 | 错误码 | 条件 |
| --- | --- | --- |
| `400` | `invalid_request` | 字段约束不满足，例如去空白后的设备名或分组名为空或超过 64 字符、配置为空或过大、布局重复列出设备 |
| `400` | `invalid_pubkey` | 创建或换绑时的公钥编码或曲线点不合法 |
| `404` | `not_found` | 目标设备不存在 |
| `404` | `group_not_found` | 指定分组不存在 |
| `409` | `pubkey_in_use` | 公钥已被其他设备记录占用 |
| `409` | `device_limit` | 新建将超过 200 台 |
| `409` | `formal_node` | 对正式节点发起凭据签发 |
| `409` | `device_key_unusable` | 设备记录中的公钥无法用作封装收件人 |
| `409` | `credential_channel_unconfigured` | 操作需要签发通道，但未配置 `ET_CLI` |
| `409` | `credential_budget` | 凭据记录达到上限且无足够可撤销项 |

## 分组与布局

| 方法与路径 | 请求 | 成功响应 |
| --- | --- | --- |
| `GET /api/admin/groups` | — | `200`，分组数组 |
| `POST /api/admin/groups` | `{name}` | `200`，分组对象 |
| `PUT /api/admin/groups/{id}` | `{name?, position?}` | `200`，分组对象 |
| `DELETE /api/admin/groups/{id}` | — | `204` |
| `PUT /api/admin/devices/{id}/group` | `{groupId}` | `204` |
| `PUT /api/admin/layout` | `{devices:[{id, groupId?, position}]}` | `204` |

分组对象为 `{id, name, position}`。分组与组内排序从 `0` 起。设备的 `groupId` 为 `0` 或 `null` 表示未分组。删除分组时，其设备回到未分组。布局请求一次提交归属与位置，每台设备至多出现一次。

## 默认配置模板

| 方法与路径 | 行为 |
| --- | --- |
| `GET /api/admin/template` | 返回生效模板 `{template}`。文件不存在或仅含空白时使用内置模板 |
| `PUT /api/admin/template` | 接收 `{template}`，返回生效模板。非空白内容原子写入 `DATA_DIR/peer.default.toml`（`0600`）。空白则删除该文件 |

模板在设备配置创建或编辑时展开，已有配置保留原文。占位符形如 `{{ KEY }}`，标识两侧允许空白。控制台填充 `{{ IP }}` 时使用完整 CIDR，例如 `10.126.126.4/24`。

新建表单从设备列表读取现有地址，取最小地址所在的 `/24`，从下一地址起选择首个未占用的主机地址，跳过网络和广播地址。没有已有地址时，从 `10.126.126.1` 起填。

内置模板来自 `builtin/peer.default.toml`。它使用 `dhcp = false`、`ipv4 = "{{ IP }}"`、三个自建 STUN 端点、`[flags] encryption_algorithm` 及种子的 UDP/TCP 公网地址。`[network_identity]` 只指定 `network_name`，由此创建的设备使用凭据身份。

## 服务清单

| 方法与路径 | 请求 | 成功响应 |
| --- | --- | --- |
| `GET /api/admin/services` | — | `200 {hash, groups}` |
| `PUT /api/admin/services` | `{groups:[…]}` | `200 {hash, groups}`，返回生效清单 |

`PUT` 按[清单格式](server.md#服务清单)全量校验并替换，空数组清除清单。清单为空时返回 `{"hash":"","groups":[]}`。缺少数组或请求无法解码时返回 `400 invalid_request`。分组、条目或整体容量不合法时返回 `400 invalid_service`，其中 `detail` 可指出分组位置、条目位置与原因。

## 发布

`GET`、`PUT /api/admin/releases` 及 `DELETE /api/admin/releases/{platform...}` 的请求与响应详见[发布 API](updates.md#发布-api)。

## 日志

`GET /api/admin/logs?limit=N` 返回 `200 {lines:[string]}`，日志按从旧到新排列，每项为原始 slog JSON 行。`limit` 默认 `200`，取 `1`–`500` 的整数，非法值返回 `400 invalid_argument`。接口读取[进程内缓冲](server.md#日志与管理页)，级别与关键字过滤由控制台完成。
