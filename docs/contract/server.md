# 服务端

## 监听与配置

控制面使用 `net/http`。设备面与管理面由同一进程提供，分别注册路由。在错误监听地址访问已知接口时返回 `404`。

| 监听面 | 路由 | 配置 |
| --- | --- | --- |
| 设备面 | `/api/v1/heartbeat`、`/livez`、`/readyz` | `HOST` 默认 `0.0.0.0`，`PORT` 默认 `8080` |
| 管理面 | `/api/auth`、`/api/admin/` 下的接口、`/admin` 及其静态资源 | `ADMIN_HOST` 默认 `127.0.0.1`，仅设置 `ADMIN_PORT` 时启用 |

`DATA_DIR` 默认 `/data`，可由命令行 `-data` 覆盖。该目录保存 SQLite 数据库与默认模板文件。

### 会话

管理口令 `AUTH_TOKEN` 必填，使用 16–128 个 ASCII 字母、数字或下划线。启动时以 Argon2id（`m=19456`、`t=2`、`p=1`）哈希。口令原文在读取后从进程环境移除。使用方式见[建立会话](admin-api.md#建立会话)。

Bearer 会话有效期为 30 天。格式为 `<payload>.<mac>`，其中 `payload` 是 `exp|nonce` 经无填充 base64url 编码后的值。`exp` 为十进制 Unix 秒，`nonce` 本身也使用无填充 base64url。`mac` 为 `HMAC-SHA256(SESSION_SIGNING_KEY, "v1|" + payload)` 的无填充 base64url 编码。`SESSION_SIGNING_KEY` 缺省时每次启动随机生成，会话随重启失效。

### 日志与管理页

服务端将 slog JSON 行写至 stdout，同时保留最近 1024 行供[管理面查询](admin-api.md#日志)。内存缓冲重启清空，持久化由运行环境接管。

管理页由 `frontend/` 构建，`frontend/dist` 通过 `go:embed` 嵌入二进制，在管理面的 `/admin` 提供。控制台三个板块各有地址：`/admin/device`、`/admin/config`、`/admin/log`，`/admin` 与未知路径改写为 `/admin/device`。静态资源按路径分流：不带扩展名且不在 `assets/` 下的缺失路径回落入口文档，带扩展名的缺失资源返回 `404`；入口文档 `no-store`，`assets/` 下的指纹产物 `public, max-age=31536000, immutable`，`public/` 复制的文件（favicon）`no-cache`。

### 运行探针

| 接口 | 行为 |
| --- | --- |
| `GET /livez` | `200`，空响应体 |
| `GET /readyz` | 校验状态目录和数据库读写，正常返回 `200 {"ok":true}`，失败返回 `503 {"ok":false}`。设置 `READYZ_TOKEN` 时，查询参数 `token` 必须匹配，否则返回 `401 unauthorized` |

## 数据模型

`DATA_DIR/mesh.db` 使用 SQLite 单连接，启用 WAL 与 `synchronous=FULL`。数据库声明位于 `server/db/db.go`。启动时按声明校验既有库的列、主键、约束与索引。未声明的普通非唯一索引不参与比对。结构不符时拒绝启动，数据库调整由运维显式处理。运行探针可另外维护 `__probe`。

### 设备与分组

| 表与字段 | 含义 |
| --- | --- |
| `device.id`、`public_id` | 内部自增主键、创建后固定的公开短标识，如 `d_8f3a1c` |
| `name`、`pubkey` | 管理显示名、非空且唯一的 Ed25519 公钥编码 |
| `config_toml`、`config_hash` | 配置原文及其摘要 |
| `created_at`、`last_seen_at`、`last_ip` | 创建时间、最近心跳时间与来源地址 |
| `hostname`、`last_config_hash`、`last_app_version`、`last_platform` | 最近的设备观测。平台使用 `GOOS/GOARCH`，尚未上报时为空串 |
| `runtime` | 最近一次运行时观测的 JSON 原文，从未上报时为空串 |
| `group_id`、`position` | 分组与组内顺序，`group_id=0` 表示未分组 |
| `auto_update` | 设备覆盖值，`NULL` 跟随发布、`0` 手动、`1` 自动 |
| `device_group.id`、`name`、`position` | 自增主键、显示名与分组顺序 |

### 发布记录

`release` 按 `(platform, slot)` 唯一，其中 `slot` 取 `client` 或 `launcher`。行存在表示该槽位已发布，取消发布时删除其行。

| 字段 | 含义 |
| --- | --- |
| `id` | 内部自增主键 |
| `platform`、`slot` | 发布平台与槽位类型 |
| `version`、`url`、`sha256`、`signature` | 工件版本、下载地址、整包摘要与发布签名，见[发布与自动更新](updates.md) |
| `notes`、`auto_update` | 客户端发布说明和包级更新策略。`launcher` 行固定为空串和 `0` |

### 凭据记录

| 字段 | 含义 |
| --- | --- |
| `id`、`credential_id` | 内部自增主键、种子侧全表唯一的 UUID v4 |
| `device_public_id` | 所属设备的 `device.public_id` |
| `state` | `pending` 为签发意图，`issued` 为已签发，`revoking` 为待撤销 |
| `expires_at` | `pending` 期间记录意图期限，签发完成后记录凭据到期时间 |
| `created_at` | 记录创建时间，Unix 秒 |

私钥不存入数据库。用于一次重发的密文只驻留内存，交付规则见[凭据签发](device-api.md#凭据签发)。

### 凭据事务

1. 签发前将该设备的总行数清理至 4 行以内，最多保留 5 行。清理先处理待撤销记录、过期意图与可撤销的过期旧凭据。保留最新凭据、设备正在使用的凭据与未过期的意图行。需要撤销尚未到期的旧凭据时，须有设备上报证明其未使用，按由旧到新清理至满足预算。任一撤销失败或预算无法满足时拒绝新增。
2. 写入 `pending` 意图行，期限为 10 分钟，再请求种子签发。校验返回标识与意图一致、私钥为 base64 编码的 32 字节值、实际到期时间在请求时间加有效期的前后 300 秒内。封装成功后将行置为 `issued` 并更新真实到期时间，再缓存密文。
3. 签发响应不合约或封装失败时执行补偿。回应中的额外标识只有确认可归属本设备后才纳入撤销。撤销失败保留记录。种子签发成功而本地提交失败时保留意图行，待后续撤销。
4. 撤销先将本地记录标记为 `revoking`，种子确认后释放该凭据的缓存并删除行。种子上无此标识视为撤销成功。待撤销记录不参与当前凭据选择，单条失败时继续处理批内其他记录。

签发、确认、撤销、删除和换绑按 `device_public_id` 串行，跨设备可并行。等待期间取消的请求退出队列。设备创建和公钥换绑共享公钥归属锁。目标占用检查先于任何外部撤销，锁持有至提交。心跳在设备锁内完成绑定复核、写入观测及响应规划。

### 摘要哈希

摘要哈希取 SHA-256 全量摘要的小写十六进制编码的前 16 个字符（64 bit）。它只用于判断两份内容是否相同，不承担完整性校验；工件完整性使用完整的 64 个十六进制字符，见[发布与自动更新](updates.md)。

| 量 | 摘要对象 | 空值 |
| --- | --- | --- |
| `config_hash` | 配置 TOML 的原始 UTF-8 字节 | 不适用，配置始终非空 |
| 服务清单摘要 | 清单规范序列化的 UTF-8 字节，见[服务清单](#服务清单) | 空串表示没有清单 |

### 配置摘要

`config_hash` 是[摘要哈希](#摘要哈希)，对象为配置 TOML 原始 UTF-8 字节。客户端直接计算本地 `config.toml` 的摘要，心跳字段为 `configHash`。原文不做空白或换行归一化。

## 服务清单

`DATA_DIR/services.json` 保存 `{"groups":[…]}`。启动时读入内存，文件不存在表示无清单。读取或解析失败时启动失败。运行期间由[管理接口](admin-api.md#服务清单)以临时文件加原子改名写入，文件权限为 `0600`。清空时删除文件。直接修改文件须重启才生效。

```json
{"groups":[{"category":"游戏服务器","services":[{"id":"csgo","name":"CSGO","protocol":"a2s","address":"10.126.126.202:27016","action":"copy"}]}]}
```

清单是一个分组数组：组的顺序就是面板上的展示顺序，服务端与客户端都不重排。

| 分组字段 | 必填 | 约束 |
| --- | --- | --- |
| `category` | 是 | 去除首尾空白后 1–32 字符，清单内唯一 |
| `services` | 是 | 组内条目，至少 1 条 |

| 条目字段 | 必填 | 约束 |
| --- | --- | --- |
| `id` | 是 | 跨分组唯一，1–32 字节，字符集 `[a-z0-9-]` |
| `name` | 是 | 1–64 字符 |
| `protocol` | 是 | `tcp`、`a2s`、`quake3` 或 `http` |
| `address` | 是 | `tcp`、`a2s`、`quake3` 使用 `host:port`，主机为 IPv4 或域名，端口为 1–65535。`http` 使用 `http://` 或 `https://` URL，长度至多 512 字符 |
| `action` | 是 | `copy` 复制地址，`open` 使用浏览器打开 |

条目总数至多 100，分组数随之不超过 100；序列化后至多 64 KiB。摘要为[摘要哈希](#摘要哈希)，对象是规范序列化结果：分组与组内条目都保持数组顺序，字段按表中顺序输出，去除格式化空白。
