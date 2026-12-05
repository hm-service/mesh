# 控制面审查回应

- 审查记录：[REVIEW.md](REVIEW.md)（基线 `b92c176`，2026-11-30T16:27:27+08:00）
- 回应时间：2026-11-30T17:30+08:00
- 未发版、未部署；只改源码与文档。

## 上轮复核项的收束

| 上轮 | 本轮 | 依据 |
| --- | --- | --- |
| F1 旧签名双协议 | 保留分支（按设备升级计划） | 8 台在线设备已在新格式上，4 台 Windows 仍离线；删除时机见 `PENDING.md` 与下方 F1 |
| F2 行数预算与密文缓存 | 本轮 F2 一并修完 | 预算改为总行数不变量；密文缓存随凭据生命周期释放 |
| F3 公钥归属并发 | 本轮 F3 一并修完 | 创建与重绑共享唯一归属锁 |
| F8 测试专用确认入口 | 本轮 F4 一并删掉 | `confirmCredential` 已删除，用例走 `Heartbeat` |
| F9 发布请求 context | 本轮 F7 一并修完 | `r.Context()` 贯穿下载、解压与验签，提交前取消不落库 |
| F10 文档旧说法 | 已同步 | `DESIGN.md`、`docs/states.md`、`docs/contract/*` 按当前实现重写 |

## 逐条回应

### [P0][F1] 当前协议仍接受旧签名形状 —— 未修（按设备升级计划暂缓）

分支与 `TestLegacySignatureWithoutCredentialIsAccepted` 都在。三台 Windows（巨灵的电脑2 `2026.11.27-106`、晴空的主电脑与巨灵的电脑 `2026.11.29-18`）仍用九行原文签名；周逸飞的电脑已升到 `2026.11.30-4`，不再需要回退。删掉分支之后这三台的下一次心跳会被判认证失败，也就再不会走到更新检查——只能人工装包才能回来，而它们当前是手动档，不会自己升级。用户的决定是等它们升级之后再删，`PENDING.md` 保留这一条并写清删除范围（`deviceAuth` 的二次验证、`core.SigningStringBeforeCredential`、那条成功契约测试）。

### [P2][F2] 凭据数据库预算及密文缓存 —— 已修

预算从「已签发行数」改成**一次新增前后都可检验的总行数不变量**：设备锁内先取完整快照，算出必须保留的行（最新签发、心跳上报的在用凭据、未到期意图）与可撤销的行（过期意图、超额旧签发），把总数降到 `credentialBudget-1` 之后才允许写新的意图行；降不下来就返回预算错误，不写意图行，也不推进外部通道。

密文缓存改成 `sealCache`：键是凭据 id，值是密文与到期时间，`take` 原子取走即删（重发固定一次），删掉重发计数与「下次访问再清扫」。确认、管理撤销、删除、重绑、超限清理以及被新签发顶替时统一 `forget`，不再有「已撤销但缓存留在内存」的窗口。

撤销执行收敛成一处：`revokeCredentialIDs` 整批共用 30 秒时限、遇错继续撤其余、返回已确认集合与首个错误；只有确认撤销之后才 `retireCredentials` 删行。任一失败即拒绝本次签发，失败行留在库里，种子侧待撤销记录不丢。

验证：`TestPruneTrimsBeyondTheBudget` 改为通过真实 `Heartbeat` 签发验证**完成后的总状态**；新增过期意图清理、意图占满预算时拒绝、补偿失败不越预算、清理失败保留记录并拒绝签发、只重发一次、确认/撤销/换钥匙释放缓存。

### [P2][F3] 公钥归属与外部副作用的一致性边界 —— 已修

`App` 增加 `pubkeyOwnership` 归属锁，`CreateDevice` 与 `RebindDevice` 都在锁内确认目标公钥空闲，并保持到提交；按设备的锁继续负责身份与凭据时序。换钥匙的归属确认在**外部撤销之前**完成，旧凭据不再先撤后败。

数据库唯一索引保留。提交失败后的语义写进注释与 `device-api.md`：外部撤销已生效而绑定未提交时，槽位仍在旧公钥上、名下没有凭据，旧钥匙下一轮心跳按「上报的 id 不在记录里」立即补签。

验证：新增创建与换钥匙并发抢同一把钥匙、两次换钥匙抢同一把钥匙、提交失败后下一轮心跳恢复；普通冲突用例保持。

### [P3][F4] 凭据模块混合三类职责 —— 已修

按职责拆成三个文件、三类数据：

| 文件 | 职责 | 出入 |
| --- | --- | --- |
| `app/credential_cli.go` | 通道层：CLI 执行与固定输出验证 | 申请 ID、TTL、context → 经验证的定长密钥与有效期；撤销 ID → 结果 |
| `app/credential_delivery.go` | 交付层：`CredentialDelivery{ID, Sealed, Expiry}` 与密文缓存 | 关联凭据 id、密文、有效期；一次取出、失效 |
| `app/credential.go` | 生命周期层：决策与封装 | 设备快照、上报状态、当前记录、时钟 → 业务决策与交付对象 |

`IssuedCredential.Secret` 与重复的 Base64 编解码、`issueLocked` 里不可达的「再解码失败」分支一并删除，测试改为按客户端路径解封后比对私钥。确认与签发改为锁内一次读取 `credentialState`（全部行、最新已签发、上报 id 是否还在），按「确认并清理 / 重发 / 签发」推进；仅测试调用的 `confirmCredential` 删除，用例迁到 `Heartbeat`。

### [P3][F5] 通用数据库写入接口 —— 已修

删掉全行读改写的 `db.DB.Update`，换成两个用途明确、列范围受限的写接口：

| 接口 | 写的列 |
| --- | --- |
| `UpdateConfig` | `name`、`config_toml`、`config_hash`，以及三态 `auto_update`（仅在给出覆盖时） |
| `Rebind` | `pubkey`，并清空 `hostname`/`last_seen_at`/`last_ip`/`last_config_hash`/`last_app_version`/`last_platform`/`runtime` |

两者都在同一事务内写后读回整行快照，零行即 `ErrNotFound`，不依赖 `RowsAffected`；`checkPubkeyFree` 与 `ErrPubkeyTaken` 契约保留。`app/device.go` 删掉前置的重复存在性查询。顺带消除了「配置写入把心跳观测列用旧快照覆盖」的丢失更新。

验证：`TestUpdateConfigTouchesOnlyItsColumns`（身份、观测、创建时间、分组、位置全不变）、`TestRebindClearsPreviousObservations`、`TestDelete`、心跳条件写入与身份不匹配的原有断言；`app` 侧补了配置编辑后观测列不变的断言。

### [P3][F6] 数据库模式验证的通用 SQLite 结构比较 —— 已修

接受域按用户的前提收紧：只接受由当前声明创建的库。

- `db/db.go` 从 740 行降到 383 行。参考库仍由同一份 DDL 在内存里生成，比较对象改成声明里每张表与每个索引的 `sqlite_master.sql` 原文，逐字一致才通过；自制的 SQL 注释/字符串/空白解析与全部元数据归一化删除。列、列序、默认值、`UNIQUE`、`CHECK` 都在同一段文本里，唯一索引同理。
- 声明外只允许两类对象：`/readyz` 的 `__probe` 表，与只影响查询的普通非唯一索引。额外的表、视图、触发器、未声明的唯一索引一律拒绝。
- 启动语义分开：文件不存在或库里没有任何对象 → 按声明建；已有对象 → 只核对，**不再先 `CREATE ... IF NOT EXISTS` 补建**（缺表/缺索引不再被静默补上）。管理员调整数据不进启动路径。声明的说明注释移到语句外——语句内的注释会被 SQLite 存进 `sqlite_master`，等于「改一句注释就要重建所有库」。
- 错误仍然点名：`table device is missing`、`table device has no unique index device_pubkey`、`table release: line "…", want "…"`。
- 重建脚本改由 `db/db.go` 生成：新增 `db/dump.go` 与 `tools/schemadump`（`go run ./tools/schemadump -rebuild device,release -o …`），`build/rebuild-device-release.sql` 已用它的输出重新生成。脚本先删声明的索引、`ALTER TABLE … RENAME TO <表>_old`、按声明原文建新表、逐列点名复制、删旧表、建回索引，单事务；不能用「建新表再改名」，SQLite 会给表名加双引号，`sqlite_master` 反而对不上。

验证：新库初始化与再次打开通过；等价但写法不同的 DDL（大小写、空白、表内注释、列序不同）现在被拒绝（`TestOpenAcceptsTheSameChecksWrittenDifferently` 改为 `TestOpenRejectsADifferentDefinitionOfTheSameObjects`）；缺表/缺唯一索引/缺列/多余列/CHECK 变化/默认值变化各有可读错误；`TestOpenDoesNotCreateMissingObjects` 复查缺对象没有被补建；`TestRebuildSQLRewritesTheDeclaration` 用旧形状建库写数据、跑生成脚本后能通过且各列不错位。

**部署前置条件**：线上 `mesh.db` 是旧手写脚本建的（改名建表留下的是 `CREATE TABLE "device"` 这类引号名），新控制面会拒绝它。下次部署必须在停服窗口内先备份、再用新脚本重建 `device`/`release`，并先在副本库上确认能起。

### [P3][F7] 发布业务、模板存储与远程工件验证耦合 —— 已修

三段各归其位，工件验证成了独立包：

| 位置 | 职责 | 出入 |
| --- | --- | --- |
| `app`（`settings.go`） | 模板文件读写与恢复；发布业务只收集输入、映射成 `db.*Slot`、一次 `db.PublishSlots` 提交 | `PublishInput` → `db.ClientSlot` / `db.LauncherSlot` |
| `app/publish` | 受限下载，以及对实际字节的版本、摘要、签名与清单成员校验 | `Request{URL, Signature}` → `Artifact{Version, SHA256}` |

- `publish.Verifier` 持有下载客户端与发布公钥，`App` 不再个别保存 `fetch`/`releaseKey`；`NewFetchClient`、`dialGuard`、`openDownload`、`fetchClientPackage`、`readPackageManifest` 与两份签名校验一起搬过去。
- 出参是 `Artifact`，不带数据库类型：待验证的输入与已验证的持久化数据因此是两个类型，不需要再重建一个只持有 URL 与签名的新对象。
- 请求输入与持久化数据仍分开：`app.LauncherPackage{URL, Signature}` 是待验证输入，`db.LauncherSlot` 是结果。
- 平台校验在有发布输入时只做一次，两槽独立、同请求原子提交、内层 `MESH4` 与外层 `MESH3` 分别验证，均不变。

取消传播（前两轮遗留）：`api/settings.go` 把 `r.Context()` 交给 `Publish`，下载用 `http.NewRequestWithContext`，解压读流与验签共用同一生命周期，提交前检查 ctx，取消即 `context.Canceled` 且不落库；总下载 60 秒时限与 200MB/32MB/64KB/256MB、条目数、zstd 预算均未变。API 对 `context.Canceled` 不再记 500。

验证：`TestPublishStopsWhenTheRequestIsCancelled` 留在 `app`（下载中途取消，`release` 表无记录）；下载、出口守卫、清单三组用例随代码搬进 `app/publish`，用例内容未改（`MaxReleaseBytes` 随之成为包内的 `maxReleaseBytes`）。

### [P3][F8] 测试专用的路由组合与无调用者函数 —— 已修

删除 `Surface`/`SurfaceAll`/`Handler`/`HandlerFor`，改为 `Server.DeviceHandler()` 与 `Server.AdminHandler()` 两个生产构造入口，各自注册路由；公共的 405 `Allow`、站点 404、`withObservability`、门控与 bearer 保留。`main.go` 改用两个入口，测试环境起设备面与管理面两台真实 handler（同一 `Server`，共享管理凭据与设备 nonce），`surface_test` 直接对两个 handler 验证路由隔离。

删除的无调用者代码：

| 位置 | 说明 |
| --- | --- |
| `app/settings.go` `validateSlotVersion` | 启动器版本已从工件提取，无管理员填版本的路径 |
| `app/config.go` `ListenPort` 与监听地址解析 | 无生产消费端；保留 `listeners` 的字符串数组类型约束（非数组仍按解析失败处理，补了测试） |
| `httpx.ReadBody` | 心跳已改用带专用上限的 `ReadBodyLimit` |
| `core.CheckPubkey`、`app.ValidAppVersion` | 仅转调的包装；测试直接验证 `ParsePubkey` 与签名版本实现 |
| `text` 的 `slot_version_required`/`slot_version_invalid` | 随 `validateSlotVersion` 一起删除（ID 与两份语言条目） |

## 验证

在本机离线环境（`GOTELEMETRY=off`、`GOFLAGS=-buildvcs=false`、Go 在 `C:\Program Files\Go\bin`）执行：

| 命令 | 结果 |
| --- | --- |
| `gofmt -l .` | 无输出 |
| `go vet ./...` | 通过，无诊断 |
| `go test ./... -count=1` | 全部通过：`mesh-server`、`api`、`app`、`app/publish`、`builtin`、`core`、`db`、`httpx`、`signing`、`text` |

未做：镜像构建与线上部署、跨端端到端联调、真实并发安装与凭据轮换的现场验证。

## 遗留

- F1 旧签名分支：记在 `PENDING.md`，要等仍在旧签名版本的三台 Windows 升级；它们现在是手动档，不会自己升，需要先开设备级自动更新或人工装包。
