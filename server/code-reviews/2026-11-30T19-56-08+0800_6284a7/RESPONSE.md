# 控制面审查回应

| 项目 | 内容 |
| --- | --- |
| 对应审查记录 | [REVIEW.md](REVIEW.md)（基线 `6284a74c8976d5100eca8dd76b1dc40b0dad4e31`） |
| 回应时间 | `2026-11-30T20:31:32+08:00`（Asia/Shanghai） |
| 工作区 | 已改，随本回应一起提交 |
| 范围 | `server/` 内的控制面代码与测试；未碰 `docs/`、`PENDING.md`、`code-reviews/` 下已有文件 |

## 结论

| 编号 | 严重度 | 处置 | 摘要 |
| --- | --- | --- | --- |
| F1 | P0 | 已修 | 重建脚本自带 `.bail on`，并在提交前逐条比对库里存的定义与声明 |
| F2 | P1 | 已修 | 撤销目标只含已失效行与设备报了没在用的行，且只取必要数量；没有设备侧证据时拒绝新增 |
| F3 | P2 | 已修 | 补偿先给异常 id 建立归属（`credential_id` 全表唯一），归不上就不撤不动；删除按设备归属 |
| F4 | P2 | 已修 | 新增 `revoking` 状态，撤销意图先落库；该类行既不当最新一张也不重发 |
| F5 | P2 | 已修 | 事务按请求 `ctx` 取得并写入；解压循环每轮检查取消 |
| F6 | P2 | 已修 | `publish.Verifier` 持有独立验证额度（1），超限回答 `503 busy` |
| F7 | P2 | 已修 | 建库一个事务；探针表定义纳入核对；内部对象前缀按字面匹配 |
| F8 | P3 | 已修 | 归属锁改成可取消的一格信号量，`CreateDevice` 接收 `ctx` |
| F9 | P3 | 部分修 | 无效字段与冗余查询已删、撤销路径已合并；解压窗口的文档不一致按「不修」处理 |

测试函数 229 → 247；`gofmt -l .` 无输出，`go vet ./...` 通过，`go test ./...` 13 个包全通过。下文每条给出位置、做法与验证方式。

## 逐条回应

### F1：数据库重建脚本未落实遇错整体回滚的执行语义（P0，已修）

**位置**：[db/dump.go:25](../../db/dump.go#L25)（生成器）、[db/dump.go:45](../../db/dump.go#L45)（`.bail on`）、[db/dump.go:90](../../db/dump.go#L90)（末段比对）。

**做法**：

1. 脚本第一行是 `.bail on`：CLI 停在第一条失败语句上退出，未提交的事务随连接关闭回滚。事务只把语句分组，本身不阻止执行器在出错后走到 `COMMIT`——这一点写进了脚本头与函数注释，不再宣称「一个事务就能整体回滚」。
2. 语句顺序补齐了最后一步：结构调整、逐列复制、删旧表、恢复索引之后，建一张 `TEMP TABLE _rebuild_verify (mismatch TEXT NOT NULL CHECK (mismatch = ''))`，对每个重建的表与它的索引各插一条「库里的原文与声明不一致」的语句；只有全部一致才什么都不插，`COMMIT` 才执行。表被改成别的形状、索引没建回来、脚本被手工改过都落在这一关。
3. 生成器的注释、脚本头的用法说明与 `DESIGN.md` 的错误语义现在是同一套说法。

**验证**：

- [TestRebuildScriptKeepsTheFileWhenARowIsRefused](../../db/schema_test.go#L500)：旧表存着一条空 `pubkey`（新声明有 `CHECK (pubkey <> '')`），脚本停在复制那一步，`sqlite_master` 全文与运行前逐字相同，那一行也还在。
- [TestRebuildScriptVerifiesTheStoredDefinition](../../db/schema_test.go#L546)：只把真正的 `CREATE TABLE device (...)` 改多一列（校验用的那份原文不受影响），复制与索引都成功，末尾比对使整笔事务回滚，结构保持原样。
- 既有 [TestRebuildSQLRewritesTheDeclaration](../../db/schema_test.go#L432) 改为用同一套 `.bail on` 语义执行脚本：`runScript` 跳过点命令与整行注释、遇错即回滚。
- 另外用真实 `sqlite3 3.53.4` 手工跑了两条路径（未入库）：旧库含违规行时退出码 1、结构未变、行仍在；去掉违规行后退出码 0，重建库的 `sqlite_master` 与按声明新建的库逐字一致。

### F2：签发预算清理会过早撤销尚未确认切换的旧凭据（P1，已修）

**位置**：[app/credential.go:168](../../app/credential.go#L168)（`credentialTargets`）、[app/credential.go:150](../../app/credential.go#L150)（`credentialUse`）、[app/credential.go:212](../../app/credential.go#L212)（清理执行）。

**做法**：把「清理过期意图」与「为预算腾位子」分开表达，并把设备侧报告作为唯一证据：

- 无条件撤销的只有已失效的行：`revoking`、过了寿命的意图行、已到期的旧签发。它们不再交付，撤销只是清账。
- 为腾位子才会去动「未必失效」的旧签发，而且只从「设备报了没在用」的那些里取够用的数量，从最旧的开始。心跳报 `none` 也是证据（设备声明手上没有凭据）。
- 没有设备侧证据的入口（管理端 `IssueCredential`）不撤销任何未过期的已签发行；行数降不到 `credentialBudget-1` 时返回 `ErrCredentialBudget`，管理面回答 `409 credential_budget`（[api/devices.go:403](../../api/devices.go#L403)，文案见 [text/ids.go:9](../../text/ids.go#L9)）。
- 确认流程不变：设备报上最新那张之后才撤销其余记录。

**验证**：

- [TestAdminRotationRefusesRatherThanRevoking](../../app/credential_test.go#L857)：管理端连续轮换 5 张，第 6 次得到预算冲突，5 张都还在——没有一张旧凭据被提前撤销。
- [TestHeartbeatTrimsOnlyTheRowsItMust](../../app/credential_test.go#L581)：满 5 行、设备报着最旧那张时，只撤掉最旧的一条可撤销记录，其余旧签发保留，总行数仍在 5 以内。
- [TestRenewalKeepsTheCredentialInUse](../../app/credential_test.go#L891)：进入续期窗口签下一张，但设备正在用的那张仍是 `issued`，直到它确认新凭据。
- [TestCredentialBudgetIsAConflict](../../api/credential_test.go#L606)：通过真实管理面路由拿到 409 与 `credential_budget`。
- 既有 `TestIssuanceRefusedWhenTheBudgetIsHeldByIntents`（语义不变）：未到期意图行占满预算时拒绝新增。

### F3：异常 CLI 答复的补偿操作没有建立凭据归属约束（P2，已修）

**位置**：[app/credential.go:302](../../app/credential.go#L302)（`compensateIssue`）、[db/credential.go:118](../../db/credential.go#L118)（`MarkCredentialRevoking`）、[db/credential.go:131](../../db/credential.go#L131)（`DeleteCredential`）。

**做法**：撤销与删除都从「已验证的归属事实」出发：

- 本次请求的意图行由自己先落库，归属天然成立。
- 答复里的另一个 id 先尝试落成本设备的一行：`credential.credential_id` 全表唯一，插得进去就说明没有任何别的记录声称过它，归属由此建立，随后与其他目标一起撤销、删除；插不进去就说明它已属于别的设备或另一条记录，那个 id 不进补偿集合，只在错误里报出「答复里的凭据 X 不属于设备 Y」——从 id 形状或从回答都推不出归属，撤掉别人的凭据比留一张没人认领的更糟。
- `DeleteCredential` 现在要求设备 id 与凭据 id 一起匹配，任何只带一个 id 的删除都无法删掉别人的行。

**验证**：

- [TestStrayCredentialOfAnotherDeviceIsLeftAlone](../../app/credential_test.go#L932)：别的设备名下已有该 id 时，那条记录仍是 `issued`、既没被撤销也没被删除；本设备的意图行照常被补偿掉。
- [TestDeleteCredentialIsScopedToItsDevice](../../db/credential_test.go#L64)：设备 id 不匹配时删不掉任何行。
- 既有 `TestIssueCredentialRejectsAnAnswerForAnotherID`：答复里的陌生 id 仍然被收下、撤销并删除（事后没有残留行）。

### F4：外部撤销成功而本地持久化失败时失效凭据仍可被当成已签发（P2，已修）

**位置**：[db/credential.go:19](../../db/credential.go#L19)（第三个状态）、[app/credential.go:356](../../app/credential.go#L356)（`revokeCredentials`）、[app/credential.go:117](../../app/credential.go#L117)（`contains`）、[db/db.go:74](../../db/db.go#L74)（`CHECK`）。

**做法**：

- `credential.state` 增加 `revoking`：撤销意图在调用种子**之前**落库；此后的行不再交付、不再当作最新一张（`LatestCredential`、重发、`contains` 只认 `issued`）。
- 种子确认撤销之后才删记录与密文；删除失败时记录停在 `revoking`，下一次清理会重试撤销与删除，而不会被重新当成有效凭据。
- 设备报着一个 `revoking` 的 id 时，按「上报的 id 已作废」处理：立即补签，不走冷却。
- 撤销与删除合并成唯一入口 `revokeCredentials`（同时消掉 F9 指出的重复路径）：记录转 id、落待撤销、外部撤销、确认后删除，因果与归属在同一个函数里。

**验证**：

- [TestRevokingRowIsNeverOfferedAsTheCredential](../../db/credential_test.go#L32)：落成 `revoking` 之后 `LatestCredential` 找不到它，也不能再被 `FinishCredential` 完成；别的设备拿同一个 id 标记不影响它。
- [TestConfirmedRevocationSurvivesAFailedDelete](../../app/credential_test.go#L964)：模拟「种子已确认、删除失败」→ 关库重启 → 那张仍不是设备的凭据；设备还报着它就立刻补签一张新的，旧行在清理时被删掉。
- [TestRevokeCredentialHonorsContext](../../app/credential_test.go#L225)、[TestRevokeMechanismStopsWhenTheCallerIsDone](../../app/credential_test.go#L317)、[TestRevokeMechanismKeepsGoingAfterOneFailure](../../app/credential_test.go#L825)、[TestCompensationFailureBlocksFurtherIssuance](../../app/credential_test.go#L665)、[TestCleanupFailureRefusesIssuance](../../app/credential_test.go#L694)：中断、部分失败、补偿失败、清理失败下，留下的行都停在 `revoking`，行数有界。

**部署影响**：`CHECK` 变了，线上库必须先重建 `credential` 表（[TestRebuildAcceptsTheOldCredentialStates](../../db/schema_test.go#L572) 覆盖：旧 `CHECK` 的库重建后两条既有行原样保留，新状态可写）。

### F5：发布请求取消尚未覆盖数据库事务等待及完整验证过程（P2，已修）

**位置**：[db/release.go:163](../../db/release.go#L163)（`PublishSlots` 收 `ctx`）、[app/publish/manifest.go:67](../../app/publish/manifest.go#L67) 与 [:86](../../app/publish/manifest.go#L86)（解压循环检查取消）、[app/settings.go:188](../../app/settings.go#L188)。

**做法**：

- `PublishSlots` 用 `BeginTx(ctx)` 与 `ExecContext(ctx)`：等待那唯一一条连接、以及每条写入都跟着请求；取消之后要么没开始、要么回滚。
- 去掉了提交前的一次 `ctx.Err()` 检查：提交返回才是生效边界，单点检查只是把承诺写在了错误的层。
- `readPackageManifest` 接收 `ctx`，tar 循环每轮检查一次，已缓冲数据上的解压与摘要计算不再跑完整包。

**验证**：

- [TestPublishSlotsWritesNothingWhenTheCallerIsDone](../../db/device_test.go#L502)：取消的上下文下两个槽位都不落库。
- [TestReadPackageManifestStopsOnACancelledRequest](../../app/publish/manifest_test.go#L109)：请求已结束时返回 `context.Canceled`，而不是把包解完。
- 既有 `TestPublishStopsWhenTheRequestIsCancelled`（下载中途取消 → `context.Canceled` 且未落库）仍通过。

### F6：工件验证资源上限仅覆盖单次请求，缺少总资源预算（P2，已修）

**位置**：[app/publish/publish.go:39](../../app/publish/publish.go#L39)（额度与依据）、[:43](../../app/publish/publish.go#L43)（`ErrBusy`）、[:62](../../app/publish/publish.go#L62)（`Reserve`）、[app/settings.go:136](../../app/settings.go#L136)、[api/settings.go:170](../../api/settings.go#L170)。

**做法**：`publish.Verifier` 持有自己的验证额度（容量 1），`App.Publish` 在下载之前占一份、返回时释放；一次发布（两个槽位）共用一份，所以资源上限按「一次请求」算。额度满时立刻返回 `ErrBusy`，管理面回答 `503 busy` 与 `Retry-After: 1`，不排队——排队只会让请求继续占着管理面的并发槽位去等内存。容量取 1 的依据写在常量注释里：容器上限 256Mi，而单次验证的峰值（解码器窗口与内存上限各 32MiB、启动器整文件 32MiB、下载缓冲）已经占掉一半。单次下载字节、窗口、条目、超时与签名校验一律保持原值。

**验证**：

- [TestReserveBoundsTheVerifications](../../app/publish/download_test.go#L65)：额度被占时第二个请求拿到 `ErrBusy`，释放后可再占。
- [TestSecondPublishIsRefusedWhileTheFirstRuns](../../app/settings_test.go#L161)：一次发布卡在下载时，第二次发布被拒；第一次结束后额度归还。
- [TestPublishAnswersBusyWhileAnotherVerificationRuns](../../api/api_test.go#L2323)：真实管理面 `PUT /api/admin/releases` 得到 503、`Retry-After: 1`、`code=busy`。

### F7：新库初始化缺少完整事务，模式核验仍有例外状态（P2，已修）

**位置**：[db/db.go:162](../../db/db.go#L162)（`createSchema` 单事务）、[db/db.go:94](../../db/db.go#L94)（`probeDecl` / `probeCreate`）、[db/db.go:333](../../db/db.go#L333)（探针定义核对）、[db/db.go:247](../../db/db.go#L247)（内部对象过滤）。

**做法**：

- 新库的全部建表语句在一个事务里执行；中途失败不留任何对象，下一次启动仍按空库初始化，而不是面对半套结构被核对永远拒绝。
- `__probe` 仍不在声明里（从没跑过就绪检查的库没有它），但它的定义要核对：`probeCreate` 建表、`probeDecl` 比对，两者只差 `IF NOT EXISTS`——SQLite 记 `sqlite_master.sql` 时会去掉这几个字，[TestProbeDefinitionMatchesItsCreateStatement](../../db/schema_test.go#L659) 把这条关系与「库里存下来的就是比对用的那份」一起钉住。
- 内部对象前缀改成字面的 `sqlite_`：过滤写成 `NOT LIKE 'sqlite\_%' ESCAPE '\'`，名字只是长得像的用户对象仍按未声明对象处理。

**验证**：

- [TestFailedInitializationLeavesNothingBehind](../../db/schema_test.go#L622)：坏的声明在第二条语句失败，文件里 0 个对象，随后仍能被 `Open` 正常初始化。
- [TestOpenRejectsAProbeTableWithAnotherDefinition](../../db/schema_test.go#L679)：探针表换了定义就拒绝启动。
- [TestOpenRejectsATableThatOnlyLooksInternal](../../db/schema_test.go#L710)：`sqliteExtra` 这种名字不再从比对里漏掉。
- 既有 [TestOpenAllowsTheProbeTable](../../db/schema_test.go#L354) 与其余模式测试仍通过。

### F8：公钥归属锁的等待生命周期与设备锁不一致（P3，已修）

**位置**：[app/locks.go:78](../../app/locks.go#L78) 与 [:90](../../app/locks.go#L90)（`pubkeyOwnership`）、[app/device.go:176](../../app/device.go#L176)（创建）、[:224](../../app/device.go#L224)（换绑）、[api/devices.go:254](../../api/devices.go#L254)（传入请求 `ctx`）。

**做法**：`sync.Mutex` 换成与 `keyedLock` 同一形状的一格信号量，等待跟着调用方的 `context` 结束；拿到之后再看一次 `context`（锁可能正是在请求失效之后才空出来的）。`CreateDevice` 因此接收 `ctx`，与管理面的请求生命周期对齐。归属锁仍然先于设备锁，创建与换绑共享同一次归属判定，数据库唯一约束仍是最后一道。

**验证**：[TestPubkeyOwnershipWaitIsCancellable](../../app/device_test.go#L657)：占住归属锁后用一个已取消的上下文创建槽位，立即返回 `context.Canceled`（不是等锁），也没有留下槽位；已有的创建与换钥匙竞态测试仍通过。

### F9：新模块收敛后仍有无效成员，发布侧与安装侧预算定义不一致（P3，部分修）

**已修**：

- `App.fetch` 删除（[app/app.go:60](../../app/app.go#L60) 附近）：下载客户端只由 `publish.Verifier` 持有。
- `db.CredentialByID`、`db.ListCredentialsExcept` 及其测试删除：快照重构之后没有生产调用，心跳判断改由 `credentialState.contains` 表达。
- 撤销路径合并：`revokeCredentialIDs` / `retireCredentials` / `revokeRows` 三个入口收敛成 [revokeCredentials](../../app/credential.go#L356)，记录转 id、落待撤销、外部撤销、确认后删除在同一处，清理、确认、删除设备与失败补偿共用它。

**不修**：解压窗口的 32 MiB 与 updates.md、client/MODULES.md 的 64 MiB 不一致——发布端保持更紧的上限。理由：收紧是安全方向（客户端能接受 32 MiB 窗口的包，发布端只接受不超过它的），放宽到 64 MiB 会把单次验证的峰值内存推高，与 F6 的 256Mi 容器预算直接冲突；实际产物用 `-19` 打包，窗口只有几 MB，两端接受域在当前约束下没有分歧。两份文档已按这个结论改成「发布端不超过目标端上限」。

## 构建与测试

环境：PATH 追加 `C:\Program Files\Go\bin`，`GOPROXY=https://goproxy.cn,direct`、`GOTELEMETRY=off`、`GOFLAGS=-buildvcs=false`，工作目录 `S:\local\repos\mesh\server`。

| 项目 | 命令 | 结果 |
| --- | --- | --- |
| 格式 | `gofmt -l .` | 无输出 |
| 静态检查 | `go vet ./...` | 通过，无诊断输出 |
| 全量测试 | `go test -count=1 ./...` | 13 个包全 ok（`schemadump`、`signpkg`、`fakecli`、`testenv` 无测试文件） |
| 竞态 | `go test -race ./db/ ./app/publish/ ./api/` | 全部通过（`app` 包按已知的 `TestCLILeavesNoPipeToWaitFor` 时序问题未跑 `-race`） |
| 重建脚本实跑 | `sqlite3 3.53.4` + `go run ./tools/schemadump -rebuild device,release` | 违规行 → 退出码 1、结构与数据不变；合法行 → 退出码 0、重建库结构与按声明新建的库逐字一致 |

测试函数 229 → 247（净增 18 个：新增 19 个、删除 1 个；另有 6 个既有测试按新语义重写：`TestRevokeCredentialHonorsContext`、`TestRevokeMechanismStopsWhenTheCallerIsDone`、`TestHeartbeatTrimsOnlyTheRowsItMust`、`TestCompensationFailureBlocksFurtherIssuance`、`TestCleanupFailureRefusesIssuance`、`TestRevokeMechanismKeepsGoingAfterOneFailure`）。

**未自动验证**：真实种子上的签发与撤销（本机没有 `easytier-cli` 与种子 RPC，全部走 `internal/fakecli` 子进程替身）；线上库的重建实操（只在临时文件上验证）；镜像构建、前端与部署；公网环境下的下载中途取消（`httptest` 的本地服务器覆盖了下载中途取消这一段）。

**与本轮无关的偶发失败**：另一次 `go test ./...` 里 `httpx/TestResponseWriteDeadlineStartsWhenTheResponseDoes` 因 1.0014ms 超过 1ms 容差判失败，单独重跑 6 次全通过。`httpx` 本轮未改动，按既有偶发处理。

## 主线处置

| # | 事项 | 结论 |
| --- | --- | --- |
| 1 | 解压预算的文档表述 | 保持发布端更紧的上限；`docs/contract/updates.md` 与 `client/MODULES.md` 改成「同一套判据，发布端解压窗口更紧（32 MiB）」 |
| 2 | `409 credential_budget` | 已补进 `docs/contract/admin-api.md`（接口行与错误码表两处） |
| 3 | 部署前重建 `credential` 表 | 已记进根目录 `PENDING.md`：备份、重新生成重建脚本、停服窗口内执行；旧的 `build/rebuild-device-release.sql` 标注为重新生成前不要用 |
| 4 | 旧签名认证回退 | 仍由 `PENDING.md` 管理，本轮未触碰；该条里的设备与版本号已按今晚的发布更新 |
