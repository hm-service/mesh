# 控制面审查回应

- 审查记录：[REVIEW.md](REVIEW.md)（基线 `dccc9a4`，2026-11-29T21:42:10+08:00）
- 回应时间：2026-11-29T22:08+08:00
- 未发布、未部署；只改源码与文档。

## 逐条回应

### [P0][F1] 通信安全边界与字段绑定 —— 未修

控制面本身不终止 TLS（`DESIGN.md` 第 1 节已写明），设备面的机密性与服务端身份由部署侧的反向代理提供；把「强制认证 TLS」放进应用，等于让同一个二进制在开发机上无法直连，而它目前也没有证书配置项。

`credentialId` 不参与签名这一点成立：它能被改，改它只影响**本设备自己**的签发与确认（报一个别人的 id 会被确认逻辑按「库里有这张吗」拒绝）。把它并入签名原文要动 `MESH2` 的九行契约、两端签名实现与测试向量，属于跨端变更，本轮未做，记入 `PENDING.md`。

### [P1][F2] 凭据签发的生命周期没有上界 —— 未修

现状是「意图行 + 冷却」，没有按设备的未完成签发数量/时长上限。修它要把自动签发、管理员轮换、未完成意图恢复、确认后撤销收敛成一套有界状态机，并想清楚「外部撤销未确认的记录」如何进入可重试的待清理状态。当前 12 台设备、单节点 manager，风险可控；改动留到有明确的失败样本之后，记入 `PENDING.md`。

### [P1][F3] 重绑失败可能已撤销旧凭据 —— 已修

`app/device.go` 的 `RebindDevice` 现在先按目标公钥查占用（`database.GetByPubkey`），命中别的槽位就返回 `ErrPubkeyTaken`，之后才调用 `revokeDeviceLocked`。数据库唯一约束仍是并发下的最后一道。

验证：新增 `TestRebindKeepsTheCredentialsWhenTheKeyIsTaken`——先造一张凭据行，再重绑到被占用的公钥，断言返回 `ErrPubkeyTaken` 且凭据行仍在（旧顺序会先撤销，返回的是「签发通道未配置」）。

### [P2][F4] 公钥校验与唯一身份的表示不统一 —— 未修

`core.CheckPubkey` 只做 base64 与长度校验，`montgomeryPublicKey` 再做一次转换；要收敛到「一套规范解析 + 成熟的 Ed25519→X25519 转换」，得先确认种子侧封装的输入范围，改错会让现有 12 台设备的身份不可用。记入 `PENDING.md`。

### [P2][F5] 心跳请求体的内存预算与容器上限不一致 —— 已修

`httpx` 新增 `HeartbeatBodyBytes = 16 KiB` 与 `ReadBodyLimit`，`handleHeartbeat` 用后者读取。心跳的每个字段都有独立的固定上限，16 KiB 是它们的合计加 JSON 编码余量。其余接口仍走 1 MiB。

验证：`go test ./...` 全量通过（`mesh-server/api` 21s）。

### [P2][F6] 上报的 runtime 允许 null —— 已修

`decodeRuntime` 在反序列化之后判 `object == nil`：`{}` 解出非 nil 的空 map，只有显式 `null` 会落到这一支，按 `invalid_request` 拒绝。

验证：`TestHeartbeatRecordsTheRuntimeReport` 扩成五个用例——对象原样落库、`[1,2]`/`null`/`"text"` 全部 400、空对象 200。

### [P3][F7] 旧数据与认证状态 —— 部分修复

- 认证三元组：`core.DeviceRequestFields.Validate` 删掉了「三个字段全空就放行」的分支，时间戳、nonce、签名现在都是必填。测试里对应的「什么都不带」用例改为期望错误。
- 数据库层的空公钥、可空的发布签名：SQLite 改列约束要重建表，线上 12 台设备的库不能就地重建。记入 `PENDING.md`，与下一次停服窗口一起做。
- `credentialId` 空串的注释已按「只保留正式节点语义」重写。

### [P3][F8] 凭据确认的测试专用入口 —— 已修

`ConfirmCredential` 收回包内，改名 `confirmCredential`，注释写明生产路径只经过心跳里的 `credentialStepLocked`。测试同包调用，行为不变。

### [P3][F9] 发布下载不传播取消 —— 未修

`Publish` 到 `fetch.Get` 之间没有 context。要把 `r.Context()` 穿过去，得同时确定「请求取消后发布事务留在哪个状态」，否则会把「半截提交」引进来。记入 `PENDING.md`。

### [P3][F10] 文案与文档 —— 已修

| 位置 | 改动 |
| --- | --- |
| `text/lang/chinese.lang`、`english.lang` | 正式节点凭据轮换、设备公钥不可用、启动器缺版本标记三条全部改写为「约束 + 需要做什么」，去掉「轮换没有意义」「它不是发布链构建出来的」这类判断 |
| `frontend/src/components/DeviceDetail.vue` | 「已换钥匙 / 接手 / 换钥匙 / 确认换钥匙」→「已更换设备公钥 / 接入 / 更换设备公钥 / 确认更换」 |
| `api/device_api.go` | 运行时上限、`notes` 字段的注释按实现重写 |
| `app/device.go`、`app/credential.go` | 去掉「宽得离谱」「兜住」「坏客户端」 |
| `DESIGN.md` | 镜像以摘要固定 + `IfNotPresent`；启动器版本取自 `MESHVERSION:` 标记；发布私钥改为「由发布流水线持有」；请求体上限补上心跳的 16 KiB；模板占位符一节去掉「洞」「没有资格」「从后门」 |
| `README.md` | 「发布包由离线私钥签名」→「由发布私钥签名（CI 从 `MESH_RELEASE_KEY` 读取）」 |
| `../docs/contract/server.md` | 启动器版本来源改为二进制里的 `MESHVERSION:` 标记 |

## 构建与测试

- `go vet ./...`：无诊断。
- `go test ./... -count=1`：全部通过（main、api、app、builtin、core、db、httpx、signing、text）。
- 前端 `pnpm build`（`frontend/`）：通过，`vue-tsc --noEmit` 无错。
- 未执行：镜像构建、线上部署、端到端协议验证、种子侧撤销的真实调用。

## 补记（2026-11-30）

本条回应之后，控制面又落了 `60d60d2..68e448b`。下表是被标为「未修」的条目现在的状态。

| 条目 | 现状 |
| --- | --- |
| [P0][F1] | `credentialId` 已并入签名原文（`MESH2` 十行，`9e84177`），两端同时上线；`deviceAuth` 在升级期仍接受九行，删它留在 `PENDING.md`。TLS 仍不终止在应用层：设备面的机密性与服务端身份由部署侧反向代理提供，这一点未变。 |
| [P1][F2] | 已修（`8aed6f4`、`da7108e`）。`credential` 表有显式 `state`（`pending` 意图行 / `issued` 已签发）；意图行寿命 `credentialIntentTTL` 10 分钟，单设备上限 `credentialBudget` 5 行，签发前先清理过期意图与超额行，已签发行超额时保留最新。状态图同步在 [docs/states.md](../../docs/states.md)。 |
| [P2][F4] | 已修（`c829b92`、`b70a601`）。`core.ParsePubkey` 是唯一解析入口（base64、32 字节、重新编码逐字一致）；`CheckPubkey`、`VerifySignature`、`sealToDevice`、`CheckDevicePubkey` 都经它；低阶点在 `montgomeryPublicKey` 被拒绝，注册与封装都会报错。 |
| [P3][F7] | 认证三元组已收紧；`device.pubkey` 与 `release.signature` 的空值约束要重建表，仍留在 `PENDING.md`。 |
| [P3][F9] | 未修，仍在 `PENDING.md`。 |

验证：`go test ./... -count=1` 全部通过——main 3.5s、api 14.2s、app 12.1s、builtin 1.8s、core 2.3s、db 5.3s、httpx 2.7s、signing 2.1s、text 2.1s。
