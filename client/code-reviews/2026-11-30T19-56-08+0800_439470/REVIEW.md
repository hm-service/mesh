# Rust 客户端代码审查

## 审查基线

- 时间：2026-11-30T19:56:08+08:00
- 分支：`main`
- 完整提交：`439470582ed954c1f2ba91952bed3bc2bb19df70`
- 工作区：审查开始时干净。
- 上轮：[审查记录](../2026-11-30T16-27-27+0800_a21202/REVIEW.md)、[修复回应](../2026-11-30T16-27-27+0800_a21202/RESPONSE.md)。检查 `a21202..439470` 提交历史与 28 个变更文件，再按现行 DESIGN、MODULES、更新契约进行全项目静态审查。
- 范围：安全设计及实现、引擎状态所有权、异步结果归属、更新授权及持久提交、安装事务、进程生命周期、通信及资源预算。前端业务交互逻辑不在范围内。无需兼容历史协议或数据，保留当前 A/B 回滚。
- 仅进行防御性静态检查及正常离线编译、已有非网络单元测试。未修改生产及测试代码，未运行安全缺陷复现、真实网络或线上验证。

## 结论

上轮的架构调整方向正确，更新器已将下载与提交职责分离，core 恢复调度已有集中状态，安装写事务不再使用可选锁，启动配置持久化入口也得以统一。但新结构还没有完整表达授权的生命周期与工件完整性：重置后的旧控制面结果仍可能被接受，启动器更新未验证实际提交字节，执行前安装信任检查仍允许失败继续执行。当前版本不建议作为通用生产部署基线。已有受控部署和本地测试结果可继续作为验证资料，仍需完成 P0 与 P1 整改、正常安装更新故障恢复验收，以及明确部署信任模型。

## 上轮逐项复核

| 上轮项 | 结论及依据 |
| --- | --- |
| F1 更新协调 | **部分接受**。`Declaration/Artifact/Grant` 与任务代次共用概念，启动器同工件策略会更新（[update.rs:923](../../crates/engine/src/update.rs#L923)），提交移回引擎（[update.rs:1072](../../crates/engine/src/update.rs#L1072)），下载完成不再直接写安装树（[update.rs:1383](../../crates/engine/src/update.rs#L1383)）。提交文件的信任边界、本次声明无效时的旧授权、实际重置时的失效仍未完整解决，见本轮 F1、F2、F4。 |
| F2 core 恢复 | 接受主要整改。恢复计划 `Idle/RetryAt/CooldownUntil` 已集中计数和时间（[run.rs:169](../../crates/engine/src/run.rs#L169)）；同规格收敛检查排期、同步启动/停止失败进入恢复（[run.rs:1266](../../crates/engine/src/run.rs#L1266)、[run.rs:1312](../../crates/engine/src/run.rs#L1312)）。进入无有效输入状态时的故障政策与身份重置仍需一致。 |
| F3 归档扫描与预算 | 接受主要整改。单次受限解包进入 `.staging`，验签及文件集合验证后才提升（[install.rs:434](../../crates/launcher/src/install.rs#L434)、[install.rs:974](../../crates/launcher/src/install.rs#L974)）；Linux 待装路径在哈希前查字节预算（[install.rs:525](../../crates/launcher/src/install.rs#L525)）。已安装槽及启动器已有暂存文件的读取成本仍见本轮 F8。 |
| F4 安装所有权 | **部分接受**。`Tx` 持真实锁，`State` 只读选槽，公共 `advance` 管理安装及候选启动（[install.rs:149](../../crates/launcher/src/install.rs#L149)、[install.rs:203](../../crates/launcher/src/install.rs#L203)、[install.rs:325](../../crates/launcher/src/install.rs#L325)）。普通启动占锁直到创建进程，但尚未关联新实例已获得运行权的确认；只读无锁回退也是已知残余，见本轮 F6。 |
| F5 Engine 职责 | 接受主要整改。`Control`、`Identity`、`Observation/Fault` 及 autostart 状态已拆分为同 crate 内模块；凭据持有但未确认不再携带不使用的 id。`Control` 和 `Identity` 尚缺少统一的取消/重置协调语义，见本轮 F1。 |
| F6 启动配置 | 接受主要整改。`client/main.rs:119` 只初始化基础数据根、实例锁；`startup::prepare` 集中读取并合并启动参数（[startup.rs:66](../../crates/engine/src/startup.rs#L66)），引擎拥有唯一 Store。不开网络前完成 CLI 配置落盘；身份重置的持久化一致性需要补齐。 |
| F7 URL 解析 | 接受重复入口合并，保留维护性建议。`Endpoint::parse` 集中解析（[remote/lib.rs:154](../../crates/remote/src/lib.rs#L154)），网络创建和设置均调用它，重定向关闭。它仍自维护 URL 语法子集；不必再为此增设第二套解析。建议使用 HTTP 库一致的结构化 URL 类型控制实际目标。 |

更早一轮 P0/P1 的处置状态如下，不能因新模块结构或曾经成功升级而自动关闭。

| 项目 | 本轮状态 |
| --- | --- |
| 控制面 TLS | 私网/回环 HTTP 明确属于部署取舍，公网明文拒绝与重定向关闭仍保留。公网生产控制面需要经认证的 HTTPS；私网地址本身不证明安全链路。 |
| 安装树信任 | **未关闭**。共享检查存在，但启动器仍日志告警后执行（本轮 F3）。 |
| 本地面板授权 | bearer 保护与 Host/Origin 检查保留。授权主体是持有令牌者，当前同用户部署模型不延伸为多用户或完整性级别隔离。 |
| 发布签名 | CI action/工具提交固定，签名私钥仍进入 CI；[release.yml:65](../../.github/workflows/release.yml#L65) 仍保留 `--clobber`，发新版本号是人工发行约定。根 [DESIGN.md:104](../../../DESIGN.md#L104)、[updates.md:119](../../../docs/contract/updates.md#L119) 与 [security.md](../../../docs/security.md) 的离线私钥描述仍需与实际 CI 签名及资产不可变政策同步。本轮未验证实际密钥管理或线上资产。 |
| Linux 自动交接授权 | 缺少整包摘要即拒绝、摘要前字节限制已成立；仍须确保持久待装状态与已授权的发布一致。 |
| 路径传递和写事务锁 | 参数传递保留，实际写事务持锁；普通启动、实例锁交接残余见 F6。 |
| 等待指定进程后复核实例 | 复核保留；旧实例退出后的失败恢复遗漏见 F5。 |
| 凭据失效 | 未关闭。等待控制面和 EasyTier 的实际失效、轮换及离线政策明确，不建议随意增加本地过期停网规则。 |

## 审查发现

### [P0][F1] 重置身份未作废控制面在途请求及其授权来源

**位置**：[settings.rs:69](../../crates/engine/src/settings.rs#L69)、[control.rs:35](../../crates/engine/src/control.rs#L35)、[control.rs:69](../../crates/engine/src/control.rs#L69)、[control.rs:76](../../crates/engine/src/control.rs#L76)、[run.rs:724](../../crates/engine/src/run.rs#L724)、[run.rs:762](../../crates/engine/src/run.rs#L762)、[run.rs:973](../../crates/engine/src/run.rs#L973)、[sync.rs:120](../../crates/engine/src/sync.rs#L120)。

**证据与影响**：普通身份换绑调用 `rebind`，控制面代次递增；但用户主动重置配置只停止 core、清理本地文件、撤回发布并调用 `reload_identity`。未配置分支仅设置 `due=None`，既没有改变请求代次，也没有清除原有 `api`。因此重置与正常心跳结果发生异步交错时，旧结果仍能通过 `is_current` 判断并进入响应处理。配置正文应用会检查当前本地配置，凭据保存和发布声明处理却没有等价检查，可能在用户已经重置后重新建立旧控制面持久状态及更新授权。另见 [settings.rs:112](../../crates/engine/src/settings.rs#L112)，首次配置时把没有 `client.json` 的残留条件视作无旧身份，未强制明确处理孤立凭据或配置。这不满足身份删除以及不同控制面数据隔离的不变量。

**建议**：将成功重置、换绑及失去当前绑定统一为显式失效转换。由该转换取消旧代次、连接、待处理响应、恢复与发布授权，并保证所有异步响应的接受条件包含当前有效绑定。持久状态的删除和新身份提交采用可恢复的一致转换，失败或中断后不允许遗留上代配置被错误关联为新身份。对正常重置与请求完成交错、删除失败及再次注册的状态转换补充回归验收，避免依赖时序恰好正确。

### [P0][F2] 启动器实际提交的可执行文件未受已验发布摘要完整绑定

**位置**：[update.rs:1072](../../crates/engine/src/update.rs#L1072)、[update.rs:1149](../../crates/engine/src/update.rs#L1149)、[update.rs:1297](../../crates/engine/src/update.rs#L1297)、[update.rs:1383](../../crates/engine/src/update.rs#L1383)。

**证据与影响**：启动器下载线程校验摘要后只向引擎返回暂存路径。更新器保留它直到当前授权成立且安装锁可取；随后 `commit_launcher` 直接调用跨卷替换函数。该函数可能直接移动文件，也可能复制到目标旁的文件再改名，并没有对最终提交字节进行摘要核对。暂存文件属于可写数据根，安装锁只串行化安装根事务，不能证明暂存内容在等待期间保持完整。移动或复制进入高权限安装树时也没有统一建立并复核最终可执行对象的信任属性。因此发布签名与实际将执行的文件之间缺少完整的提交边界。本轮仅确认静态约束缺失，未验证任何实际替换行为。

**建议**：在受信安装事务内，使用受控目标文件及有限资源读取进行最终工件摘要校验，将实际将提交的文件与当前已验证发布声明绑定，校验失败保持旧启动器。跨卷过程以受保护的目标侧暂存为提交对象，确认完整内容和权限属性再原子替换；记录新摘要、版本及失败状态。统一处理暂存文件失效、复制失败及资源上限，避免仅凭旧下载结果的 `PathBuf` 代表已验证工件。

### [P0][F3] 安装树不受信时仍继续创建高权限客户端进程

**位置**：[install.rs:1283](../../crates/launcher/src/install.rs#L1283)、[install.rs:1299](../../crates/launcher/src/install.rs#L1299)、[install/lib.rs:32](../../crates/install/src/lib.rs#L32)、[engine/startup.rs](../../crates/engine/src/startup.rs)。根 [security.md:29](../../../docs/security.md#L29) 仍将当前用户列为允许写入的主体，须同步实际安装权限白名单及执行前检查的真实语义。

**证据与影响**：启动器调用 `verify_install_tree`，但其失败分支只记录 `LAUNCHER_TEXT_INSTALL_UNTRUSTED`，随后仍调用 `launch::start`。注释解释为普通用户启动器不能收紧 DACL，首次安装依靠已启动客户端执行收紧。这个流程可以处理某些安装权限初始化问题，但不能提供执行前可信路径的保证。高权限客户端进程内的检查和后续权限修复不能追溯保护进程创建这一边界。该缺口是更早审查的未关闭项，本轮 `Tx` 与只读 `State` 拆分没有改变它。

**建议**：由受信的安装操作在候选槽可执行之前建立完整路径信任并验证，正常启动以及回滚均要求执行前检查成功。首次安装、已有安装修复和只读启动应有明确权限模型；无法建立信任时提示需要受控安装/修复，不执行未确认的槽内容。检查范围包括实际启动依赖对象及安装根完整控制关系，Windows 所有权、DACL 和 UAC 及 Linux 实际文件权限通过正常平台验收。保留签名验证及客户端自身安全检查作为独立层次。

### [P1][F4] 无效或不再适用的发布声明之后，旧声明仍能被推进

**位置**：[update.rs:367](../../crates/engine/src/update.rs#L367)、[update.rs:392](../../crates/engine/src/update.rs#L392)、[update.rs:888](../../crates/engine/src/update.rs#L888)、[update.rs:904](../../crates/engine/src/update.rs#L904)、[run.rs:772](../../crates/engine/src/run.rs#L772)、[update.rs:246](../../crates/engine/src/update.rs#L246)、[update.rs:571](../../crates/engine/src/update.rs#L571)。

**证据与影响**：收到无发布声明的响应会撤回旧发布；收到不符合版本、失败预算、完整性或真实性要求的发布则直接返回，不改变旧声明与授权。心跳处理此后仍调用 `advance_update`。这无法表达上一轮要求的“当下的发布声明与授权”：在正常发布配置变更、新版本暂时不适用或记录错误的情况下，设备仍可继续处理上次有效的授权。自动授权取消时只清空 `Grant`，而 Windows 已提交但尚未交接的工件仍可能留在固定待装路径；撤回工件时删除失败被忽略且内存事实直接丢弃。Linux 的自动路径把持久待装信号写入包和摘要之后即退出，通常没有后续转换机会，因此需要明确这就是不可撤销的事务接收点，不能把 Windows 尚未交接和 Linux 已交接的固定文件语义混为一谈。

**建议**：完整成功响应中的当前发布统一生成 `Absent/Rejected/Verified` 结论，并由对应转换处理先前授权和未接收工件。区分暂存字节能否保留复用、当前发布是否可安装、安装事务是否已持久接收；无效或撤回的声明不能继续推进旧授权。制定固定路径清理失败后的可恢复状态、包与授权记录的原子确认规则，保留离线时已有合法数据面策略，避免将控制面临时连接失败等同于主动撤回。正常测试覆盖发布变更、手动/自动策略切换、提交失败、撤回与后续重新声明。

### [P1][F5] Windows 交接后早期安装失败没有统一恢复已有版本

**位置**：[update.rs:847](../../crates/engine/src/update.rs#L847)、[update.rs:653](../../crates/engine/src/update.rs#L653)、[install.rs:755](../../crates/launcher/src/install.rs#L755)、[install.rs:771](../../crates/launcher/src/install.rs#L771)、[install.rs:783](../../crates/launcher/src/install.rs#L783)、[install.rs:835](../../crates/launcher/src/install.rs#L835)。

**证据与影响**：Windows 引擎创建启动器进程成功后执行退出。启动器等待原客户端退出之后，包路径解析、下载、大小检查、摘要读取及比较仍在 `Tx::advance` 之前；这些错误直接返回。只有随后 `advance` 的安装/启动失败分支执行 `restore_after_failure`。由于 Windows 启动器没有常驻 supervisor，正常磁盘读取失败、下载失败或文件完整性校验不通过时，已有有效旧槽虽未被修改，客户端却可能停止运行，需再次人工启动。选槽或修复 current 失败也单独返回，应按是否有可安全恢复槽以及原进程是否已确认退出来决定恢复行动。

**建议**：安装事务的失败分类应描述交接进程事实、旧槽可用性及候选进程状态，并涵盖工件获取、校验和提交的完整过程。旧客户端已退出、存在可信有效旧槽且没有其它实例或候选进程存活的情况下，错误出口统一尝试恢复。保留首次安装无旧槽、无法确认进程停止及不可信槽等必须拒绝恢复的情形。正常故障验收覆盖窗口内包缺失、校验错误、权限/磁盘错误及启动确认失败，核对旧版本运行恢复结果而非只检查槽仍存在。

### [P2][F6] 安装锁与客户端实例运行权的交接仍缺少贯穿启动的确认

**位置**：[install.rs:667](../../crates/launcher/src/install.rs#L667)、[install.rs:678](../../crates/launcher/src/install.rs#L678)、[install.rs:706](../../crates/launcher/src/install.rs#L706)、[install.rs:767](../../crates/launcher/src/install.rs#L767)、[install.rs:887](../../crates/launcher/src/install.rs#L887)、[client/main.rs:127](../../crates/client/src/main.rs#L127)。

**证据与影响**：新的真实 `Tx` 写锁确实串行化写事务。普通启动的写锁或只读 `read_guard` 只存在于 `launch_with_key`，函数返回已创建的进程后立即释放；新客户端在自己的启动流程中稍后才取得数据根实例锁。安装方的 `client_running` 取得实例锁后立即释放，不能持有它等待整个事务完成。两类锁各自有效，但没有定义从普通启动持锁状态到新实例运行状态的确认交接。读锁不可读时无锁继续的例外也保留。常规并发启动与维修窗口内的安装不能据此保证互斥，运行中的客户端与槽事务可能观察不一致。

**建议**：明确普通启动、实例取得运行权、安装写事务与启动确认的互斥协议。设立可靠的已初始化安装锁，失败与不存在均有清晰恢复路径；通过子进程取得实例运行权的确认完成普通启动交接，确保不会因等待双方持有互相需要的锁而死锁。保留已确认候选退出之前禁止启动旧槽的现有条件。多账户、不同数据根、普通启动与手动安装并发的真实平台验收仍未完成。

### [P2][F7] 启动器版本及摘要来源不同，无法证明本地降级比较针对实际文件

**位置**：[update.rs:310](../../crates/engine/src/update.rs#L310)、[update.rs:935](../../crates/engine/src/update.rs#L935)、[update.rs:1101](../../crates/engine/src/update.rs#L1101)、[launcher/main.rs:50](../../crates/launcher/src/main.rs#L50)、[launcher/main.rs:89](../../crates/launcher/src/main.rs#L89)、[layout.rs:56](../../crates/install/src/layout.rs#L56)。

**证据与影响**：`LauncherState::read` 从实际启动器文件计算摘要，却从数据根的 `launcher.json` 读取版本。版本是启动器进程启动时写入的值，替换成功只更新当前引擎内存。Linux 常驻启动器更换磁盘启动器文件后，现有 supervisor 仍可启动新的客户端进程，新的引擎从盘读到的已安装摘要和启动器版本记录可能描述不同文件。Windows 直接启动或异常重启也需要处理相同事实不一致。这使“已装哪一份”的版本比较无法保证始终以实际磁盘版本为依据，降级策略可能错误判定。上轮修复回应的术语已更正，但存储结构未形成摘要与版本绑定。

**建议**：本地版本与摘要作为同一份已验证产物事实持久化，加载时必须核对实际文件身份；或者直接从已验证工件自身导出版本。更换过程中保留崩溃后可恢复的一致记录，未知及不匹配的状态明确报错或进入受控维修流程，不凭独立的旧版本文本进行降级判定。覆盖常驻启动器不重启而客户端重启、替换中断和记录读取异常等正常场景。

### [P2][F8] 更新资源上限没有覆盖所有本地工件读取与提交路径

**位置**：[install.rs:956](../../crates/launcher/src/install.rs#L956)、[install.rs:1209](../../crates/launcher/src/install.rs#L1209)、[install.rs:1276](../../crates/launcher/src/install.rs#L1276)、[update.rs:1334](../../crates/engine/src/update.rs#L1334)、[update.rs:1390](../../crates/engine/src/update.rs#L1390)、[update.rs:1297](../../crates/engine/src/update.rs#L1297)。

**证据与影响**：归档输入及解包预算已经统一，属于本轮确认的进展；已安装槽的 `verify` 对清单列出的实际文件直接计算摘要，未使用累计字节和时间预算。引擎对旧固定包的复用比较、启动器暂存文件的复用比较，也直接使用 `artifact::matches`。元数据长度限制与实际流读取字节数、文件类型及时间约束是不同事实；正常文件异常或暂存残留可使安装、启动与更新的读取延长至非预期时间。跨卷启动器提交的整文件复制已从下载线程进入引擎事件循环，也可能让状态推进在慢存储情况下长时间暂停。

**建议**：在共享 artifact 层统一文件类型、长度、实际流读取和时间约束，固定包、旧暂存件、已安装文件集合采用适当累计预算。提交的耗时工作应和授权接收点形成明确边界，避免阻塞整个引擎，同时保持当前声明验证、持锁写事务及最终实际工件校验。文档分别标明传输、归档、摘要和持久化的预算与失败责任。无需为这些预算创建重复的预扫描流程。

### [P2][F9] 仅安装启动器的手动更新可能成功后返回无更新错误

**位置**：[run.rs:609](../../crates/engine/src/run.rs#L609)、[update.rs:525](../../crates/engine/src/update.rs#L525)、[update.rs:1072](../../crates/engine/src/update.rs#L1072)、[update.rs:1121](../../crates/engine/src/update.rs#L1121)。

**证据与影响**：`Cmd::ApplyUpdate` 先执行 `apply_pending_launcher`，随后执行 `apply_update` 产生 API 回复。如果当前仅有启动器发布且已有已验证暂存件，手动授权后可以在第一步同步提交，成功时清除启动器声明。第二步发现客户端包及启动器声明均为空，将返回 `NOTHING_TO_INSTALL`，与第一步完成的真实动作相矛盾。手动与自动策略切换时保留已验工件是正常状态，不能假定这一分支不存在。

**建议**：将用户更新请求建模为一次对两种当前声明的授权协调及结果汇总，回复以请求被接受或实际结果为准，避免后一产物处理根据前一产物已经改变的状态反推用户请求是否有效。保留双产物依赖顺序及启动器替换完成后再交接客户端包的规则。

## 工程结构及待确认项

- 当前 `Tx/State`、引擎单事件循环、`Control/Identity` 狭窄模块及 core 进程句柄归属保留。下一步应以实际跨域约束定义状态转换，而非继续增加全局字段或无业务职责的抽象。尤其要让身份代次成为控制请求和发布授权共同的边界。
- `Endpoint` 已实现入口归一化，但仍是较长的手写 URI 语法实现（[remote/lib.rs:227](../../crates/remote/src/lib.rs#L227)）。应优先考虑使用传输库一致的标准解析结果执行政策。当前审查未发现经验证的具体边界突破，不列安全复现结论。
- EasyTier 对凭据实际失效、已建立会话、core 进程关闭及离线策略仍需要成对验收。现有 `CoreFailure::Input` 不消耗尝试次数，是否需为临时本地 IO 故障独立恢复排期，应依据实际失败分类决定。
- 上轮回应称已经通过 Windows/WSL 全量测试及三台设备自动升级。该记录是历史 fixer 验证结果；本轮没有访问这些设备，不能将其记为本轮实测。供应链密钥管理、真实启动权限、系统服务长跑及故障恢复仍需相应确认。

## 本轮验证

| 本机 Windows 离线命令 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过，退出码 0。 |
| `cargo test --workspace --locked --offline --no-run` | 通过，全部 workspace 测试目标编译完成。 |
| `cargo test -p mesh-install -p mesh-state -p mesh-text --lib --locked --offline` | 通过，共 80 项（安装 47、状态 19、文案 14），0 失败。 |

本轮未执行完整网络相关测试套件、Linux 目标/实际 systemd、真实 Windows UAC、并发进程安装或线上验证。未运行任何漏洞复现或攻击试验。上述发现基于静态源码中的实际状态约束和错误分支，整改后的平台行为需通过正常验收确认。
