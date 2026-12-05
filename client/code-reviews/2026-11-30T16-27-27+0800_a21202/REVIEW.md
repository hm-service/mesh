# Rust 客户端代码审查

## 审查基线

- 时间：2026-11-30T16:27:27+08:00
- 分支：`main`
- 完整提交：`a21202b887c6120bd67e6d70a0c2694372fccaa4`
- 工作区：审查开始时干净。
- 上一轮：[审查记录](../2026-11-29T21-42-10+0800_c27d11/REVIEW.md)、[修复回应](../2026-11-29T21-42-10+0800_c27d11/RESPONSE.md)。核对该轮基线 `c27d11` 至本提交的 48 个变更文件、后续提交历史及现行设计文档。
- 范围：客户端、启动器、核心进程管理、持久化、面板服务端、控制面通信、构建与发布。重点是等效简化、过度防御、模块职责与状态所有权；无需历史协议、历史数据兼容。保留当前 A/B 安装与故障回滚语义。前端业务逻辑不在范围内。
- 本轮进行防御性静态审查、正常离线编译及已有非网络单元测试，不修改生产或测试代码，不运行线上或漏洞复现测试。

## 结论

优先整改更新协调、core 恢复调度与安装器事务。这三个问题具有可证实的状态组合或重复处理成本，适合以相同外部协议和同一个引擎事件循环进行内部重构。现有 `mesh-core` 持有子进程句柄、`mesh-install` 共享安装规则、`CoreSpec` 比较收敛、`mesh-launcher` 独立恢复启动等决策合理。无需通过重新拆分为多个 crate 或额外引入事件总线实现本次简化。

本轮重点问题仍需修复，上一轮安全整改已明显推进，但整包预算、路径信任模型及运行平台验收仍有未关闭事项。仅据本轮构建及局部单测不足以作生产就绪承诺。

## 上轮复核

| 上轮 | 结论 | 当前依据 |
| --- | --- | --- |
| F1 TLS | 部分接受 | [settings.rs:151](../../crates/engine/src/settings.rs#L151)、[remote/lib.rs:109](../../crates/remote/src/lib.rs#L109)、[remote/lib.rs:415](../../crates/remote/src/lib.rs#L415) 已限制公网明文且关闭重定向。私网/回环 HTTP 是当前明确的部署取舍，使用者须信任其完整传输路径；尚未达到通用生产环境强制服务端认证的原要求。两个手写 URL 解析入口仍需统一（本轮 F7）。 |
| F2 安装信任 | 部分接受 | [install/lib.rs:32](../../crates/install/src/lib.rs#L32)、[launcher/install.rs:479](../../crates/launcher/src/install.rs#L479) 把校验统一到共享模块并前移到执行前；Windows 不再允许当前用户 SID 作为安装写主体，Linux 检查祖先及槽内文件。Windows 安装树当前检查仍以 DACL 为主，启动器自身及所有权、真实 ACL/UAC 与部署的完整保证尚需确认。[win.rs:120](../../crates/install/src/win.rs#L120)。 |
| F3 本地管理身份 | 接受实现，限定部署 | [guard.rs:43](../../crates/panel/src/guard.rs#L43) 已新增 bearer 校验；配置文件持久化重唤醒与同一 OS 用户可读取令牌是明确的单用户模型。回环 Host/Origin 与 bearer 是不同边界，两者均应保留。通用多用户、高低完整性隔离仍不能由此推导。 |
| F4 供应链 | 部分接受 | `20de6c7` 已将第三方 action 与签名工具固定到提交；[release.yml:65](../../.github/workflows/release.yml#L65) 仍允许 `--clobber` 覆盖同名资产。仓库文档已说明 CI 使用发布私钥，但 [根 DESIGN.md:104](../../../DESIGN.md#L104) 与 [根 security.md:64](../../../docs/security.md#L64) 仍描述为离线保存。独立受控签名阶段、资产不可变性及实际密钥管理与发布授权仍未验收。 |
| F5 自动交接缺摘要 | 接受修复，限定原问题 | [install.rs:333](../../crates/launcher/src/install.rs#L333) 自动待安装缺摘要时拒绝并清理，显式手工路径独立。摘要与完整发布授权的独立验证仍有提升空间，不应因简化重新允许隐式安装无摘要包。 |
| F6 根目录与锁 | 部分接受 | [launch.rs:105](../../crates/launcher/src/launch.rs#L105)、[launch.rs:256](../../crates/launcher/src/launch.rs#L256)、[update.rs:1027](../../crates/engine/src/update.rs#L1027)、[autostart/windows.rs:217](../../crates/engine/src/autostart/windows.rs#L217) 已传递数据根；安装锁移回安装根。[install.rs:146](../../crates/launcher/src/install.rs#L146) 的可选锁仍令只读和写事务混在同一对象（本轮 F4）；不同账户、自定义数据根并发安装尚未验收。 |
| F7 等待实例 | 基本接受 | [install.rs:534](../../crates/launcher/src/install.rs#L534) 已在 PID 等待后统一检查实例锁。获得后立即释放的实例观察不具有贯穿整个安装事务的互斥语义，进程等待错误分类及并发启动另见 F4 的事务边界。 |
| F8 凭据失效 | 保留待确认 | [run.rs:1222](../../crates/engine/src/run.rs#L1222) 仍不根据凭据过期时间决定启动；控制面与 EasyTier 的失效、轮换和离线保留策略须先明确。未接受为已完成修复，也不建议直接新增客户端过期强制停网规则。 |
| F9 资源预算 | **不接受完整关闭** | [install.rs:988](../../crates/launcher/src/install.rs#L988) 已限制摘要记录长度和格式，但 [install.rs:341](../../crates/launcher/src/install.rs#L341) 依然在调用 `install` 前求整包摘要，字节上限仅在 [install.rs:242](../../crates/launcher/src/install.rs#L242) 检查。归档首次扫描也遗漏解码器窗口预算。本轮 F3。 |
| F10 旧路径兼容 | 接受 | `resolve_package` 与相应迁移用例已经删除，`Source::File` 直接使用指定路径（[install.rs:549](../../crates/launcher/src/install.rs#L549)）。旧格式拒绝测试无需删除，因为它们约束当前格式严格性。 |
| F11 Store 延迟错误 | 接受修复 | [state/lib.rs:164](../../crates/state/src/lib.rs#L164) 权限初始化失败直接返回错误，删除保存失败原因而返回成功对象的机制。但启动仍分别打开两次 Store，本轮 F6。 |
| F12 文案 | 接受主要整改 | 此前 core 不存在、设备公钥未授权、重启及安装槽文案均已修订，`MODULES.md` 引用 Go 原型已删除。后续改动仍留下少量历史对照型注释和关于所有权的过时注释，可随相应模块重构清理。 |

## 审查发现

### [P1][F1] 两套更新协调模型已经出现正常业务语义漂移

**位置**：[update.rs:123](../../crates/engine/src/update.rs#L123)、[update.rs:148](../../crates/engine/src/update.rs#L148)、[update.rs:270](../../crates/engine/src/update.rs#L270)、[update.rs:393](../../crates/engine/src/update.rs#L393)、[update.rs:824](../../crates/engine/src/update.rs#L824)、[update.rs:864](../../crates/engine/src/update.rs#L864)、[update.rs:901](../../crates/engine/src/update.rs#L901)、[update.rs:1195](../../crates/engine/src/update.rs#L1195)。

**证据**：客户端包用 `Offer + Artifact + task + intent + retries`，同一版本、摘要的 URL/说明/自动策略可逐次更新；启动器工件则用 `installed_sum + installed_version + tried + task + pending`。启动器 `tried` 的摘要判重早于更新 `pending` 和策略判定，一旦进入手动等待状态，同摘要的新地址及手动→自动策略变化都不会刷新。撤回时只清 `pending`，下载线程中的 `replace_launcher` 在校验和持锁后直接修改安装树，不能由引擎确认当下发布声明和授权。另见 [settings.rs:86](../../crates/engine/src/settings.rs#L86)，身份变化清理的是客户端包状态，没有统一作废启动器发布声明。客户端包自身的 `try_apply` 在持锁提交失败时清除 `intent`、却保留 `offer.auto_tried = true`（[update.rs:535](../../crates/engine/src/update.rs#L535)）；Linux 无意图时不准备包（[update.rs:623](../../crates/engine/src/update.rs#L623)），与失败后下一次心跳自动恢复的注释不一致。

**简化建议**：以两种产物各一份当前发布声明（版本、摘要、来源、策略）为唯一授权依据，共用发布真实性校验、工件准备、工件归属、授权状态和任务代次规则。每种工件保留必要的专有动作，而非强做一个包办所有平台行为的泛型更新器。采用下列状态分解即可删掉分散的 `tried`、独立 `pending`、多处 `auto_tried` 修正以及跨方法猜测状态的分支。

| 部分 | 状态/职责 |
| --- | --- |
| 当前发布 | 无声明 / 已验证声明，刷新 URL 和策略；身份变化或撤回作废。 |
| 单次工件准备 | 未准备 / 传输任务 / 已验证暂存 / 失败，任务关联发布身份。撤回时在途下载可完成，但不得自动提交；文件归属与清理显式。 |
| 安装授权 | 无 / 手动 / 自动；是否已处理由安装授权及结果表示。自动授权失效时禁止提交，允许按既定策略重试。 |
| 提交 | 启动器原地替换与客户端 A/B 交接是两个不同提交器。只有当前授权成立且工件验证成功才进入短提交阶段，并串行获得安装锁。 |

保留单飞、Windows 提前下载、Linux 按意图下载、两类重试政策、旧任务消息隔离、签名与版本/摘要验证、安全落盘及客户端退出交接行为。后台线程负责有明确输入/输出的下载与验证，不决定最终发布授权。若为避免阻塞引擎而需要专用提交线程，应由引擎明确签发提交决定并设置不可撤销的事务接收点。

**收益及验证**：减少并行状态模型和重复失效逻辑。先修正上述策略刷新与旧授权问题，再用现有更新状态测试扩展同摘要分支、撤回、身份变化、提交失败和重试的正常状态转换校验。该部分属于已证实业务错误与结构改进，不能直接宣称所有实现修改均为旧行为等价。

### [P2][F2] core 重试调度有多个事实来源，错误路径未走统一调度

**位置**：[run.rs:231](../../crates/engine/src/run.rs#L231)、[run.rs:499](../../crates/engine/src/run.rs#L499)、[run.rs:843](../../crates/engine/src/run.rs#L843)、[run.rs:909](../../crates/engine/src/run.rs#L909)、[run.rs:931](../../crates/engine/src/run.rs#L931)、[run.rs:964](../../crates/engine/src/run.rs#L964)、[run.rs:1275](../../crates/engine/src/run.rs#L1275)、[run.rs:1311](../../crates/engine/src/run.rs#L1311)。

**证据**：重试由 `revive`、`revive_attempt`、`core_halted`、`halted_until`、`last_core_started_at` 共同描述，`Revive` 的 attempt 与 `revive_attempt` 是两处计数来源。`revive_core` 对同步收敛失败使用 `revive.attempt + 1` 再排期，而异步失败使用全局 `revive_attempt`，两个档位不在同一转换更新。初次按磁盘配置启动调用 `ensure_core_or_report`，同步启动失败仅写 fault 与日志；如果控制面也不可达，缺少 core 自身排期入口。`ensure_core` 只检查 hung/cooldown 布尔条件，未将恢复排期纳入是否可重新启动的规则，成功心跳的收敛路径可以绕过仍未到期的重试计划。此外 `rebind` 重置次数及挂起但未清空已有 `revive`。

**建议模型**：将 core 实例与恢复计划分开所有。实例仍由 `mesh-core` 进程线程通过已有 `Lifecycle` 独占句柄，引擎保存其代次、期望规格和已确认运行事实；恢复计划收敛为 `Idle`、`RetryAt(时刻)`、`CooldownUntil(时刻)` 三态及唯一的连续失败计数。计数与最近就绪时间由恢复计划的 transition 更新。旧 core 尚未确认退出而重试已挂起是合法组合，不能把进程状态与调度状态压成同一个互斥枚举。

`next_deadline` 只从调度状态读取期限；异步进程事件及同步开始/停止失败统一反馈；新身份、手工重连、挂起到期采用明确的重置转换。普通心跳仍可推进配置事实变化的收敛，自动恢复的尝试须受既定计时策略控制。明确区分新输入导致的替换与相同输入的恢复尝试。保留当前 30 秒固定重试、10 次一轮、10 分钟暂停、60 秒健康判断，以及无法确认旧实例停止时不创建第二个实例的规则。

**收益及验证**：无需额外线程或通用调度器。删除冗余的截止时间条件与手工同步多个标志的代码。对正常倒计时、连续同步/异步故障、身份变更、旧实例仍存活及心跳不可达场景，分别验证尝试次数、日志和快照。故障路径修正与等效调度重构分开提交。

### [P2][F3] 安装工件被完整扫描两次，重复实现已遗漏资源约束

**位置**：[install.rs:255](../../crates/launcher/src/install.rs#L255)、[install.rs:286](../../crates/launcher/src/install.rs#L286)、[install.rs:341](../../crates/launcher/src/install.rs#L341)、[install.rs:779](../../crates/launcher/src/install.rs#L779)、[install.rs:866](../../crates/launcher/src/install.rs#L866)、[install.rs:1029](../../crates/launcher/src/install.rs#L1029)。

**证据**：`read_manifest_with` 完整扫描压缩归档，使候选槽在预检拒绝时保持不变；`unpack_with` 再次打开并遍历相同归档，分别重复条目数、路径、解压长度和时间判断。两遍同用一个 `Budget`，但首次扫描的 zstd 解码器没有第二遍的 `window_log_max` 限制。上轮待安装包大小问题也仍存在，Linux 在摘要计算之前没有走共享字节限制。重复安全判据既增加解压 I/O 又已出现不一致。

**建议模型**：单次受预算的处理流水线。统一入口打开外部工件并先限定压缩长度，按同一时限、窗口、条目数、写出长度与清单长度进行解压，在同一安装文件系统内写入隔离暂存目录，拒绝不合规条目和重复文件名，验证发布清单及完整落盘文件集合。所有验证通过后由已持锁的安装事务重新确认槽归属和发布授权，将暂存目录提升为候选槽，然后按现有启动确认和回滚路径执行。

该方案需要保留以下语义，否则不能视为等效：预检失败不修改当前槽及已有候选槽；暂存限于约定文件系统且有明确磁盘预算，不使额外目录永久占用空间；异常退出后的暂存目录由下一次事务有界清理；候选槽提升必须有明确中断恢复语义；完整清单签名、文件摘要和文件类型的落盘验证以及执行前路径信任检查不删减。确认这些条件之前，最低成本修法是复用一套归档条目校验及解码器构造，先关闭首遍遗漏，并保证所有入口在哈希前运行字节限制。

**收益及验证**：去除一套完整归档解析/扫描、统一预算与错误分类，保持坏包不接触候选槽及有效 A/B 回滚。原有包格式、版本规则、签名、预算、槽选择测试可继续使用；新增正常预检失败、暂存中断与候选提交恢复验证。此处属于有实质资源成本的重复实现，落盘验证不是过度防御。

### [P2][F4] 安装所有权对象混合只读启动与写事务，锁与写权限未形成类型约束

**位置**：[install.rs:87](../../crates/launcher/src/install.rs#L87)、[install.rs:141](../../crates/launcher/src/install.rs#L141)、[install.rs:175](../../crates/launcher/src/install.rs#L175)、[install.rs:533](../../crates/launcher/src/install.rs#L533)、[install.rs:667](../../crates/launcher/src/install.rs#L667)、[install.rs:684](../../crates/launcher/src/install.rs#L684)、[supervisor.rs:42](../../crates/launcher/src/supervisor.rs#L42)、[lock.rs:17](../../crates/install/src/lock.rs#L17)。

**证据**：`Owner` 理应证明存在安装锁，但 `own_with_key` 在打开锁文件权限不足时构造 `_lock: None`。只读启动仍调用 `prepare`，后者不仅选槽，还尝试删除或修复 current；安装事务在取得可选锁之后再调用写 `.write-probe` 的 `ensure_install_root_writable`，没有根据是否持有真实锁决定可否安装。安装根可写性和锁文件可打开性是不同事实，写探针也不保证目标槽及整个事务可写。Linux supervisor 的 `round` 和显式安装入口各自组合安装/选择/回退逻辑，进一步依赖调用顺序维持不变量。实例锁在 `client_running` 中获得即释放，仅是状态观测。

**建议模型**：提取无副作用的槽读取和选择（输入为 current 及两槽经验证结果，输出为已选槽或无可用槽）。普通 Windows 启动无需安装写权限，按现行策略选择并启动，启动成功由客户端提交 current。需要修复 current、安装、消费待装包与删除旧槽时，必须有携带实际 `Lock` 的安装事务对象，锁获取失败立即终止写路径。写探针可去除，真实操作错误按权限分类并保留详细原因。选择算法、启动确认、候选失败计数、发布工件检查和回退由公共事务规则提供；Linux/Windows 仅保留监督子进程、服务接管及普通启动行为差异。

如果只读启动与当前写事务必须相互排斥，应明确选择适用的跨进程同步方案；不能简单将普通启动改成完全无同步读取。实例停止、候选启动之间的并发约束也应由事务定义，而非释放瞬间被观察为静止就假定持续静止。保持原有只有确认候选已停止才允许回退的保证。

**收益及验证**：去除可选锁、防御式权限探针和无锁状态下写失败再继续的组合；以编译期模块边界代替分散的调用约定。验证普通只读启动、拥有写权限的安装、持锁冲突、current 修复失败、有效旧槽回滚和 Linux 服务归还。不能把 `Owner` 去锁简化为所有入口都直接操作文件。

### [P3][F5] Engine 是单一事件所有者，但内部各领域缺少窄状态与操作边界

**位置**：[run.rs:204](../../crates/engine/src/run.rs#L204)、[run.rs:286](../../crates/engine/src/run.rs#L286)、[run.rs:531](../../crates/engine/src/run.rs#L531)、[run.rs:730](../../crates/engine/src/run.rs#L730)、[run.rs:1320](../../crates/engine/src/run.rs#L1320)、[sync.rs:64](../../crates/engine/src/sync.rs#L64)、[update.rs:313](../../crates/engine/src/update.rs#L313)、[views.rs:183](../../crates/engine/src/views.rs#L183)。

**证据**：`Engine` 同时公开进程实例、轮询控制状态、身份和配置文件、更新、STUN、路径、自动启动与展示相关 `pub(crate)` 字段，`sync.rs`、`settings.rs`、`update.rs` 通过 `impl Engine` 对同一聚合及文件操作任意访问。文件拆分只划定源代码位置，没有把“谁能更新哪组事实”的约束表达出来。F1/F2 正是这种交叉写入产生的具体漂移；更新代码能在多个入口改变 intent，core 恢复代码能按不同路径改变计数。额外的消息或线程会扩大而非缩小状态同步成本。

**建议划分**：保留一个 `Engine` 组合根与一个事件循环；逐步让领域状态成为有明确定义转换入口的同 crate 模块，使调用图与实际职责一致。

| 模块 | 归属和操作边界 |
| --- | --- |
| engine/run | 初始化、事件路由、独立期限合并、调用领域转换、对外发布快照。 |
| control | 当前服务端绑定、请求代次、请求在途状态、回包及退避；只输出成功响应或连接失败事实。 |
| identity/config | 读取、保存、清理和授权代次的事务；提供 core 启动所需的短期输入与上报字段。 |
| core coordination | 期望/确认规格及恢复计划，向 `mesh-core` 发命令、消费事件。`mesh-core` 仍唯一持有 OS 句柄。 |
| update | F1 的发布、授权、任务与产物事实；仅此模块协调更新动作。 |
| views | 从以上只读事实生成快照和展示字段，不反向修改领域状态。 |

拆分顺序应以 F1/F2 的约束和相应测试为驱动，而非按行数机械切分。继续使用具体数据结构和函数，私有化新边界内字段，减少跨域依赖。状态组合只有在需要验证、可独立测试或拥有独立生命周期时才引入新类型。

进一步可以缩小已有内部模型：[sync.rs:36](../../crates/engine/src/sync.rs#L36) 的 `CredentialState::Held(String)` 中 id 在生产用途从未被读取，最终只有 `Skip`（正式节点或已持有未确认）、`Missing` 和 `Loaded(id)` 三种协议上报动作。可由同一只读查询直接生成三态值，保留正式节点优先、磁盘存在与 core 确认加载的区别，不要用磁盘凭据 id 替代已确认 id。此简化不改变过期策略或服务端契约。

### [P3][F6] 启动配置职责跨主程序与引擎分布，正常启动重复初始化状态目录

**位置**：[client/main.rs:117](../../crates/client/src/main.rs#L117)、[client/main.rs:184](../../crates/client/src/main.rs#L184)、[client/main.rs:277](../../crates/client/src/main.rs#L277)、[run.rs:293](../../crates/engine/src/run.rs#L293)、[run.rs:305](../../crates/engine/src/run.rs#L305)、[settings.rs:35](../../crates/engine/src/settings.rs#L35)、[state/lib.rs:164](../../crates/state/src/lib.rs#L164)。

**证据**：主程序首先 `Store::open`，然后获取实例锁；即使发现已有实例，也已执行配置目录初始化及权限操作。新实例创建引擎后，`spawn` 再次打开同一目录，创建第二个 Store 及密钥缓存。主程序的 `configure` 只需要读取已有客户端配置、判断无配置 headless 是否允许启动、将命令行覆盖项合并为 Settings 命令。引擎接收 Settings 后再读取已有配置。此结构重复持久化入口、读文件与安全初始化，并使权限初始化错误的报告方式取决于先失败在哪一处。

**建议**：主程序负责定位运行上下文、必要的基础数据目录和实例锁，以及已有实例的面板唤醒；首次实例的安全 Store 只打开一次并交给引擎。命令行覆盖及 headless 配置要求可作为启动输入，由引擎在开始网络和 core 前统一读取、验证、合并，再提供启动结果。桌面无配置仍可打开设置页，headless 缺配置仍失败，既有身份、公钥和配置创建时间的语义不变。须保留配置目录安全初始化、写入前失败关闭与启动确认等待实际就绪。

**收益及验证**：消除两次权限初始化、第二份 Store 缓存和两处配置合并；主程序不再直接读业务配置。测试首次启动、二次唤醒、仅覆盖设备名、仅覆盖地址、无配置 headless、无配置桌面、初始化失败。为确保行为一致，在接口变化前先确认 CLI 合并与启动错误时的可见日志时序。

### [P3][F7] 控制面 URL 规范化和安全校验存在两份手写解析

**位置**：[settings.rs:151](../../crates/engine/src/settings.rs#L151)、[settings.rs:186](../../crates/engine/src/settings.rs#L186)、[remote/lib.rs:88](../../crates/remote/src/lib.rs#L88)、[remote/lib.rs:109](../../crates/remote/src/lib.rs#L109)、[remote/lib.rs:135](../../crates/remote/src/lib.rs#L135)。

**证据**：设置模块与 `remote` 模块分别拆分 scheme、authority、端口及 IPv6 括号，随后 HTTP 传输库还会自行解析 URL。重复字符串分割并不能保证两个入口和实际 HTTP 目标具有相同含义；`Client::new` 对非 HTTP scheme 也只跳过明文检查，不统一校验允许协议。两处入口分别验证是合理的（UI 与已有磁盘数据语义不同），重复语法解析与规则则无必要。

**建议**：把结构化控制面地址解析、规范化、明文政策归到 `mesh-remote` 或专门现行地址类型；设置入口负责用户输入和错误展示，持久化值在加载和创建网络客户端时经同一个解析器审核。为等效迁移保留现有缺省协议、私网/回环例外与 URL 末尾处理策略，明确限制实际线上可用 scheme，继续禁止重定向。使用与传输库一致的标准解析，验证合法地址域、端口、IPv4/IPv6 和无效输入，避免自写第二套只用于防御的解析规则。是否最终取消私网 HTTP 仍由部署安全策略定夺。

## 保留及待确认的重构构想

- 保留 A/B 候选安装确认、完整签名与文件集合验证、权限边界、令牌及 Host/Origin 两层判据。重复验证若发生于不同信任边界或不同时间点，不属于过度防御。
- `desired_spec` 读取配置及身份材料，而 `start_core` 又调用 `refresh_identity` 并重新读取密钥与凭据（[run.rs:1222](../../crates/engine/src/run.rs#L1222)、[run.rs:1319](../../crates/engine/src/run.rs#L1319)）。可研究以一次受控本地读取产生用于规格比较和启动的短生命周期输入（含 Expect 与身份材料），避免配置解析和 DPAPI 解封重复。但配置文件需要防止外部同步修改导致读取与实际启动不一致；现有实现允许磁盘外部修改，哈希每轮从磁盘重算，因此先明确文件所有者和外部编辑语义，保留启动前检查，不将私钥纳入长期 `CoreRun` 规格。
- `mesh-core::CoreThread::Lifecycle` 已用互斥枚举合理表达 `Idle/Probing/Ready/Stuck`（[thread.rs:71](../../crates/core/src/thread.rs#L71)），与引擎的业务协调不重复。不要为了减少状态而取消进程句柄所有权、探测超时或旧代次事件屏蔽。
- 本轮未发现必须增加新 crate、通用 service trait、第二个事件循环的需求。优先在现有 crate 的模块边界内按职责重构。

## 验证记录

| 本机 Windows 离线命令 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过。 |
| `cargo test --workspace --locked --offline --no-run` | 通过，编译完整 workspace 测试目标，未执行所有测试。 |
| `cargo test -p mesh-install -p mesh-state -p mesh-text --lib --locked --offline` | 通过，共 79 项（安装 46、状态 19、文案 14），0 失败。 |

未运行完整 suite（本机沙箱的回环网络测试此前存在绑定限制），未进行 Linux 与真实 Windows UAC、并发进程安装、服务管理、真实控制面/EasyTier 网络或 CI 发布验证。所有建议的目标模型尚未实现；报告基于可见源码、已确认的状态转换和现有测试，不将架构设想称为已经验证的等效实现。
