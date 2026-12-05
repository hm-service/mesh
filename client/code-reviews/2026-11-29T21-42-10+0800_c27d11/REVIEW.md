# Rust 客户端代码审查

## 审查基线与范围

- 审查时间：2026-11-29T21:42:10+08:00
- 分支：`main`
- 完整提交：`c27d11aae495f6a3adee6716378c86a65fafb60f`
- 开始时工作区：干净（`git status --short` 无输出）。
- 上轮基线：`3c47e13`，见[上轮审查](../2026-11-28T14-20-46+0800_3c47e1/REVIEW.md)及[修复回应](../2026-11-28T14-20-46+0800_3c47e1/RESPONSE.md)。检查了审查记录历史与该基线至本轮提交的 diff（74 个文件），随后对当前设计、核心与进程生命周期、安装器、持久化、控制面通信、面板服务端、构建发布及文案进行静态检查。前端业务交互逻辑不在本轮范围内。
- 审查假设：无需兼容历史协议、数据或目录布局；当前 A/B 版本的回滚属于运行时故障恢复，仍须保留。
- 本轮仅做防御性静态分析及正常本地构建、现有测试；未做漏洞复现或在线验证，未修改生产及测试代码。

## 结论

**不建议按当前状态上线生产使用。** 控制面身份和响应完整性、操作系统提权边界、本地管理 API、发布签名的信任模型还需关闭关键风险；安装根与数据根的职责分离后，路径传递、事务互斥和待安装记录还存在不一致。可继续作为受控开发环境使用。发布前需完成 P0 项整改、P1 正常路径修复，并通过 Windows 真实 UAC、自启动、更新回滚及 Linux 服务生命周期的验收。

## 上轮复核

| 上轮编号 | 复核结论与依据 |
| --- | --- |
| F1 | 基本成立。`bind` 先停止运行中的 core，再清除旧配置和凭据（[settings.rs:67](../../crates/engine/src/settings.rs#L67)）；`ensure_core` 对空期望规格明确停止（[run.rs:1239](../../crates/engine/src/run.rs#L1239)）。凭据失效的独立策略仍见本轮 F8。 |
| F2 | 成立。候选安装时检查 current，确认函数等待候选槽提交（[install.rs:210](../../crates/launcher/src/install.rs#L210)、[install.rs:426](../../crates/launcher/src/install.rs#L426)）。后续 `prepare` 对无法修复 current 的情况放宽以允许 Windows 低权限启动；这项放宽须与实际安装权限和候选检查共同约束。 |
| F3 | 决策层成立。创建失败、未确认、无法确认停止为不同结果（[install.rs:102](../../crates/launcher/src/install.rs#L102)、[install.rs:355](../../crates/launcher/src/install.rs#L355)）；无法确认停止时不回退。真实 UAC、Linux 强制结束后的进程清理仍须验收。 |
| F4 | 主要修复保留。更新状态区分 offer、工件、失败类型与重试意图（[update.rs:77](../../crates/engine/src/update.rs#L77)、[update.rs:123](../../crates/engine/src/update.rs#L123)、[update.rs:610](../../crates/engine/src/update.rs#L610)）；同工件状态与元数据不再用单个布尔值代替。 |
| F5 | 主要修复保留。落盘成功后明确进入 `Committed`（[update.rs:535](../../crates/engine/src/update.rs#L535)），提交后交接独立处理。后续数据根分离导致路径和事务归属出现新问题（F6）。 |
| F6 | 部分成立。已增加归档资源预算、清单大小限制，且显式安装在计算整包摘要前检查字节数（[install.rs:519](../../crates/launcher/src/install.rs#L519)）。Linux 隐式待安装路径尚未使用同一完整入口（F5、F9）。 |
| F7 | 接受后续修复。历史 `--boot-check` 参数已删除，启动确认仅使用 current；无需维持旧参数兼容。 |
| F8 | 成立。只有 `heartbeat.update.config` 存在才调用配置更新（[run.rs:720](../../crates/engine/src/run.rs#L720)），普通无变化响应不再走缺正文分支。 |
| 跨端 nonce 饱和 | 503 与 401 区别处理，均不删除本地身份（[run.rs:687](../../crates/engine/src/run.rs#L687)）。 |

上轮另记的固定工件覆盖问题已有修复（[update.rs:1150](../../crates/engine/src/update.rs#L1150)）。配置下发已改为独立 `config` 对象，空配置语义仍须在两端契约验收中明确。上轮暂缓的 C1、C2、C3、C4、C6 分别在本轮 F3、F2、F5、F1、F8 重新评估；由于本轮要求上线评估，暂缓本身不视为已关闭。

## 审查发现

### [P0][F1] 控制面连接未强制 TLS，响应真实性与生命周期策略缺少完整信任边界

**位置**：[settings.rs:149](../../crates/engine/src/settings.rs#L149)、[remote/lib.rs:86](../../crates/remote/src/lib.rs#L86)、[remote/lib.rs:358](../../crates/remote/src/lib.rs#L358)、[run.rs:707](../../crates/engine/src/run.rs#L707)、[run.rs:627](../../crates/engine/src/run.rs#L627)。

**证据与影响**：地址未填写协议时自动补 `http://`，显式 HTTP 同样合法。`remote::Client::new` 直接接收持久化地址，网络请求没有集中强制 HTTPS 或明确重定向策略。设备自身请求签名可认证请求者，凭据密封封装可保护针对设备的私钥机密性，但均不能独立认证控制面响应发送者。配置、凭据元数据和生命周期、更新策略都是引擎消费的控制指令；发布签名只覆盖规定的工件字段。明文或未经认证的控制连接不具备这些指令所需的完整性保证。

**建议**：控制面 URL 使用结构化解析，在设置入口、配置加载和网络层统一要求 HTTPS 和正常证书校验，明确禁止降级重定向。若开发需要 HTTP，应为显式、隔离于生产的配置。修订信任模型，记录 TLS、设备签名、凭据封装、发布签名分别承担的职责；核对控制字段和凭据生命周期的一致性。

### [P0][F2] 高权限执行的路径权限检查不完整，且检查晚于执行

**位置**：[launcher/install.rs:157](../../crates/launcher/src/install.rs#L157)、[launcher/install.rs:439](../../crates/launcher/src/install.rs#L439)、[launcher/launch.rs:101](../../crates/launcher/src/launch.rs#L101)、[startup.rs:35](../../crates/engine/src/startup.rs#L35)、[win.rs:146](../../crates/state/src/win.rs#L146)、[win.rs:239](../../crates/state/src/win.rs#L239)、[permissions.rs:54](../../crates/state/src/permissions.rs#L54)、[permissions.rs:80](../../crates/state/src/permissions.rs#L80)。

**证据与影响**：启动器验证槽清单及文件后执行客户端；目录权限自检却位于已启动的引擎内。Windows 的检查仅覆盖安装根与其祖先，且将当前用户 SID 列为受信写入主体，没有验证所有者及实际槽、启动器、客户端、运行时依赖文件的访问控制。常规用户进程与该用户的管理员令牌并不具有相同操作系统权限。Linux 检查只覆盖指定目录和两个可执行文件，`metadata` 跟随符号链接，未覆盖完整祖先、全部运行依赖及目录替换权限。签名验证仍是重要保障，但不能替代执行时路径的可信性。标准系统安装位置提供额外保障，自定义安装位置没有等效的完整保证。

**建议**：制定统一的高权限安装路径及所有权策略，安装时建立、启动器执行前验证；验证真实路径和全部必要运行对象，避免未经批准的重解析或链接，不将任意当前用户写权限视为管理员权限。把平台权限检查下沉到安装模块或独立共享模块，启动器与客户端共用，同步验证自更新目标和自启动任务。Windows 的权限规则需按实际令牌及有效访问权验收。当前静态分析未运行任何提权验证。

### [P0][F3] 本地管理面板的同源限制不能识别操作系统管理身份

**位置**：[panel/http.rs:29](../../crates/panel/src/http.rs#L29)、[guard.rs:3](../../crates/panel/src/guard.rs#L3)、[guard.rs:24](../../crates/panel/src/guard.rs#L24)、[router.rs:168](../../crates/panel/src/router.rs#L168)、[router.rs:394](../../crates/panel/src/router.rs#L394)。

**证据与影响**：服务只监听回环地址并校验浏览器来源，但判据允许非浏览器请求，且没有建立调用方的 OS 用户或管理员身份。管理 API 包含控制面地址设置、自启动、重置、升级和退出操作，服务以管理 TUN 所需权限运行。部署在多用户 Linux 主机或 Windows 不同完整性级别环境时，回环地址可达性与授权主体范围不一致。文档所述「同一用户」假设无法由当前接口实现。既有单用户使用取舍不能直接扩展为通用生产模型。

**建议**：明确授权主体，优先使用带 OS 访问控制的本地 IPC 或独立低权限 UI 与受控高权限服务通信；浏览器界面需要与该授权主体绑定的会话，并继续保留同源及 CSRF 保护。限制高权限副作用入口，按用户/权限隔离验收。上线如限定单用户托管环境，也必须明确这一受限部署前提。

### [P0][F4] 签名私钥进入通用 CI，发布策略与信任根设计不一致

**位置**：[build-windows.yml:49](../../.github/workflows/build-windows.yml#L49)、[build-windows.yml:111](../../.github/workflows/build-windows.yml#L111)、[build-linux.yml:45](../../.github/workflows/build-linux.yml#L45)、[build-linux.yml:98](../../.github/workflows/build-linux.yml#L98)、[release.yml:64](../../.github/workflows/release.yml#L64)。

**证据与影响**：两平台工作流从环境读取 `MESH_RELEASE_KEY` 并在 runner 签名；签名工具直接 clone 默认分支，部分外部 action 使用可变 tag。根安全设计宣称离线私钥与发布机隔离。实际信任边界包含工作流、runner、签名工具及其依赖，范围大于文档声明。此外 release 工作流允许 `--clobber` 既有同版本资产，与版本—摘要不可变的控制面发布模型存在冲突。以上为配置事实，未读取密钥或访问发布系统。

**建议**：明确实际发布信任链，签名使用独立受控签名阶段及最小权限；固定第三方 action 和签名工具的已审查提交，生成可核验构建记录。版本号与工件摘要固定绑定，已发布资产拒绝覆盖，新的构建使用新的版本。生产发布前完成密钥托管、轮换、撤销和权限验收。

### [P0][F5] Linux 隐式更新交接容许缺少整包授权记录

**位置**：[update.rs:1140](../../crates/engine/src/update.rs#L1140)、[install.rs:305](../../crates/launcher/src/install.rs#L305)、[install.rs:958](../../crates/launcher/src/install.rs#L958)。

**证据与影响**：引擎在 Linux 提交待安装包时明确生成 `update.tar.zst.sha256`；常驻启动器读取结果为 `None` 时仍执行隐式安装。包内 MESH4 签名及版本检查仍存在，但由控制面授权的完整工件与本次自动交接之间的绑定不再必要。这将明确手动安装与自动安装的不同信任条件混在一个隐式入口。独立的摘要文件和包文件也没有单个持久提交边界；摘要本身不是发布签名的独立证明。

**建议**：明确手动安装入口与自动安装事务。自动待安装要求完整、规范、已认证的发布记录，缺失、不匹配或读取失败均拒绝安装并可观测地清理事务；记录包含版本、平台、整包摘要及签名，启动器独立复核，并使用原子就绪记录提交授权。保留显式手动安装的签名清单策略，由操作者明确选择。无需保留仅根据固定文件名恢复历史更新包的分支。

### [P1][F6] 数据根参数未沿进程链传递，安装互斥身份绑定错误

**位置**：[layout.rs:143](../../crates/install/src/layout.rs#L143)、[launcher/main.rs:40](../../crates/launcher/src/main.rs#L40)、[client/main.rs:105](../../crates/client/src/main.rs#L105)、[launcher/launch.rs:48](../../crates/launcher/src/launch.rs#L48)、[launcher/launch.rs:101](../../crates/launcher/src/launch.rs#L101)、[launcher/launch.rs:248](../../crates/launcher/src/launch.rs#L248)、[launcher/install.rs:136](../../crates/launcher/src/install.rs#L136)、[update.rs:1011](../../crates/engine/src/update.rs#L1011)、[update.rs:1027](../../crates/engine/src/update.rs#L1027)。

**证据与影响**：CLI 提供 `--data-root`，启动器和客户端分别解析。启动器创建客户端只传 `--root`，引擎交接启动器只传包路径、PID 和摘要；导致显式数据目录在跨进程时丢失，锁、身份、配置、更新记录可能不属于同一运行实例。安装所有权锁由 `data` 计算，两个数据根指向同一安装根时各自取得不同锁，不能保证同一物理 A/B 安装目录的单写入者不变量。默认目录且同一用户的常规路径可正常工作，但公开覆盖参数与多账户部署均存在异常。

**建议**：将解析、验证后的安装根与数据根组成不可变运行上下文，从启动器到客户端、更新交接及自启动统一传递。安装事务互斥身份必须由规范化的实际安装根决定，实例互斥由数据根决定；令牌和同步对象应具备适当 OS 权限。测试自定义数据根、自定义安装根、不同用户和并发安装的正常状态转换。将所有权和路径传递集中到 `mesh-install`，避免多个调用方重复推导。

### [P1][F7] 手动安装在等待指定进程后未重新核对客户端实例状态

**位置**：[install.rs:495](../../crates/launcher/src/install.rs#L495)、[launch.rs:215](../../crates/launcher/src/launch.rs#L215)、[install.rs:677](../../crates/launcher/src/install.rs#L677)。

**证据与影响**：无 `--wait-for` 时检查实例锁，有该参数时只等待指定 PID，之后直接开始安装。Windows `OpenProcess` 失败不区分进程不存在与其它失败。等待某个进程退出并不能证明拥有实例锁的客户端已经退出，安装事务的运行实例前置条件未统一执行。普通测试、人工维修以及进程状态发生变化时可能出现不符合预期的安装行为。

**建议**：等待结果只提供进程生命周期信息，安装事务开始前必须以统一实例归属机制确认静止状态；区分无法访问和确实退出，约束等待参数为真实交接事务的一部分。互斥与 F6 一同修复并验收，避免检查后与新的客户端启动竞争。

### [P2][F8] 凭据有效期没有进入本地期望规格与状态模型

**位置**：[run.rs:1186](../../crates/engine/src/run.rs#L1186)、[run.rs:1214](../../crates/engine/src/run.rs#L1214)、[sync.rs:198](../../crates/engine/src/sync.rs#L198)、[sync.rs:215](../../crates/engine/src/sync.rs#L215)。

**证据与影响**：凭据型 core 规格由磁盘凭据 id 决定，没有根据有效期约束是否应继续启动；本地 `Held` 与 `Loaded` 也不表达过期或不可用。到了失效时间、本地只有旧凭据或控制面不可达时，当前客户端仍将可读取的凭据视为期望规格。EasyTier 对数据面凭据实际有效性的处理属于独立边界，本次未确认其真实行为，因此不据此推断已过期凭据仍可入网；客户端的生命周期状态与恢复语义本身缺失。

**建议**：与控制面确立签发、更新、确认与失效的状态模型，明确过期时的停止/刷新规则、时钟误差和离线策略，并给出可观测状态。验收到期前轮换、到期且控制面不可用、持有但未加载、控制面恢复后重新获取；避免只比较 id。

### [P2][F9] Linux 待安装摘要读取与整包哈希缺少统一资源预算

**位置**：[install.rs:315](../../crates/launcher/src/install.rs#L315)、[install.rs:519](../../crates/launcher/src/install.rs#L519)、[install.rs:963](../../crates/launcher/src/install.rs#L963)。

**证据与影响**：显式安装路径在整包 SHA-256 计算之前检查文件大小；Linux 隐式待安装路径先求摘要，随后在安装函数中执行上限检查。摘要记录通过 `read_to_string` 一次性读取，没有固定长度约束。这使上轮 F6 的资源上限未在所有正常入口一致执行。异常磁盘文件可占用非预期内存、I/O 和启动时间。

**建议**：自动/手动安装共享一个工件校验入口，在读取前约束摘要记录及包大小，验证 SHA-256 规范长度，确保流式计算过程同样受字节预算约束；将签名、字节上限、解包预算的结果封装为已校验工件，避免路径选择产生不同安全语义。

### [P2][F10] 显式包路径仍含旧布局兼容回退

**位置**：[install.rs:509](../../crates/launcher/src/install.rs#L509)、[install.rs:661](../../crates/launcher/src/install.rs#L661)、[install.rs:1959](../../crates/launcher/src/install.rs#L1959)。

**证据与影响**：`resolve_package` 对不存在的 `--file` 路径退回数据根固定文件名。其注释和测试明确服务于历史安装根至数据根迁移；当前无需旧数据兼容。对手工指定的不存在路径，若数据根有待装包，调用方收到的结果可能与明确指定的工件不同。显式路径应具有可解释、确定的语义。

**建议**：删除该兼容函数及对应迁移测试，直接验证调用方指定文件；隐式自动更新只消费自身事务记录（F5）。对状态或授权格式的旧版本检测如用于拒绝不合法输入，可保留严格格式验证和拒绝测试；删除历史格式的接受、迁移、默认回退以及失效的实现注释。当前 A/B 恢复策略继续保留。

### [P3][F11] 生产权限校验职责泄漏到测试专用的延迟错误接口

**位置**：[state/lib.rs:167](../../crates/state/src/lib.rs#L167)、[state/win.rs:115](../../crates/state/src/win.rs#L115)、[client/main.rs:117](../../crates/client/src/main.rs#L117)、[startup.rs:48](../../crates/engine/src/startup.rs#L48)。

**证据与影响**：`Store::open` 创建并修改配置目录权限，但将失败保存在 `harden_error` 而仍返回成功，注释给出的理由是测试需要临时目录。客户端先打开 Store，随后引擎由另一个入口读取权限错误。Windows 的子项遍历还忽略目录枚举失败与单项枚举错误，无法确保预期保护全部应用。生产状态持久化模块对于“可打开但不可安全使用”缺少类型边界，调用方必须额外记得执行启动闸门。

**建议**：安装信任校验与数据目录安全初始化划为独立的明确步骤；生产打开失败即返回带路径与原因的错误，禁止返回状态似乎可用的 Store。测试使用明确受控临时目录或测试专用依赖，生产接口规范无需为测试降级。目录枚举与子项保护失败均应明确传播。Linux 数据根属主、权限与路径约束一同纳入契约。

### [P3][F12] 文案存在口语化、旧功能提示与设计事实漂移

**位置与建议**：以下为实际文本抽查，建议统一术语、先给出可操作事实及必要动作，删除类比和不准确的遗留提示。

| 位置 | 现有文本或事实 | 建议 |
| --- | --- | --- |
| [chinese.lang:9](../../crates/text/lang/chinese.lang#L9)、[english.lang:11](../../crates/text/lang/english.lang#L11) | “请在设置页填写 core 路径” | 当前引擎从安装槽定位 core（[run.rs:1288](../../crates/engine/src/run.rs#L1288)）；改为“未找到 EasyTier 核心程序 {0}，请修复安装”。英文同步。 |
| [chinese.lang:263](../../crates/text/lang/chinese.lang#L263) | “控制面不认这把钥匙…已有槽位…换钥匙重填” | “设备公钥未获控制面授权（{0}）。请在控制台注册设备或重新绑定公钥。” |
| [chinese.lang:180](../../crates/text/lang/chinese.lang#L180)、[chinese.lang:181](../../crates/text/lang/chinese.lang#L181) | “拉起当前版本”“已重新拉起” | “当前版本启动失败”“已重新启动当前版本”。 |
| [chinese.lang:195](../../crates/text/lang/chinese.lang#L195) | “客户端停不下来，可能仍在运行” | “无法确认候选槽 {0} 的客户端已退出：{1}”。 |
| [chinese.lang:196](../../crates/text/lang/chinese.lang#L196) | “用 mesh --file <包> 装一个” | “无有效安装槽。请执行 mesh --file <安装包> 安装客户端。” |
| [chinese.lang:268](../../crates/text/lang/chinese.lang#L268)、[chinese.lang:271](../../crates/text/lang/chinese.lang#L271) | “尚未拿到凭据”“还没有控制面地址” | “尚未获取凭据”“未配置控制面地址”。 |
| [chinese.lang:337](../../crates/text/lang/chinese.lang#L337) | “ERROR 收紧安装目录权限失败” | 当前对应 `config/` 初始化错误（[startup.rs:68](../../crates/engine/src/startup.rs#L68)），改为“配置目录权限初始化失败”。日志等级由日志元数据表示。 |
| [README.md:14](../../README.md#L14)、[MODULES.md:13](../../MODULES.md#L13)、[MODULES.md:56](../../MODULES.md#L56)、[MODULES.md:62](../../MODULES.md#L62) | “零依赖地板”“筐” | “无 workspace 内部依赖的基础模块”；“禁止用途不明确的通用模块”。 |
| [README.md:15](../../README.md#L15)、[DESIGN.md:59](../../DESIGN.md#L59) | `bin/version.json` | 当前清单路径为 `bin/<槽>/version.json`。 |
| [DESIGN.md:55](../../DESIGN.md#L55)、[DESIGN.md:69](../../DESIGN.md#L69) | 收紧安装目录 ACL、Linux 依赖部署权限 | 明确当前代码的权限检查范围和实际部署约束；随 F2 修订。 |
| [MODULES.md:120](../../MODULES.md#L120)、[guard.rs:1](../../crates/panel/src/guard.rs#L1) | 与 Go 原型逐项对应 | 当前实现无旧协议兼容要求，以现行 EasyTier RPC 契约及测试向量为依据；删除已废弃原型路径和比较式说明。 |

跨端根文档位于客户端仓库以外，以下仅记录位置和具体整改建议。

| 根文档位置 | 建议 |
| --- | --- |
| [README.md:80](../../../README.md#L80) | A/B 更新职责与实现不符。启动器解包并校验候选槽，客户端启动就绪后提交 current。 |
| [DESIGN.md:23](../../../DESIGN.md#L23)、[DESIGN.md:35](../../../DESIGN.md#L35) | “通行证”“踢掉”“可选装饰”改为“network_secret 无法单节点撤销”“撤销凭据后节点失去相应入网权限”“解封失败时拒绝该凭据”。 |
| [DESIGN.md:103](../../../DESIGN.md#L103)、[docs/security.md:8](../../../docs/security.md#L8)、[docs/security.md:112](../../../docs/security.md#L112) | 离线签名声明须与 CI 一致；“被拿下之后”改为“信任根失陷后的影响”，“入网即入伙”改为“节点间无访问控制”。 |
| [docs/contract/server.md:84](../../../docs/contract/server.md#L84)、[docs/contract/updates.md:168](../../../docs/contract/updates.md#L168) | 统一启动器版本来源为经校验的产物版本标记与相应发布记录。 |
| [docs/contract/device-api.md:174](../../../docs/contract/device-api.md#L174) | 公钥转换描述的“前 31 字节”与实现不符，应描述完整 32 字节与最高位处理，并以跨端向量验证。 |

## 工程结构判断

现有 engine 单事件循环及 `CoreSpec` 期望状态汇合值得保留，已经避免为配置、凭据、名称切换分别创建一套 core 生命周期；独立启动器也是 A/B 恢复和平台提权的必要边界。本轮建议集中简化的是安装事务及权限模块的职责，而不是合并全部二进制。路径上下文、安装所有权、包授权与资源校验应在共享安装模块形成一套一致规则（F2、F5、F6、F9）；引擎负责请求授权及下载计划，启动器负责验证并提交安装，状态模块负责安全持久化，面板负责受授权的控制指令。这样能去除当前由不同进程重复推导根目录、锁、待安装文件和权限失败状态的分支。

## 验证记录

| 本机 Windows 命令（客户端仓库） | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过，退出码 0。 |
| `cargo test --workspace --locked --offline --no-run` | 通过，所有 workspace 测试目标编译完成，未运行其用例。 |
| `cargo test -p mesh-state -p mesh-install -p mesh-text --lib --locked --offline` | 通过，安装 44 项、状态 19 项、语言 14 项，共 77 项，0 失败。 |

未运行完整 suite（当前沙箱此前的回环网络测试存在绑定限制）、Linux 目标、真实管理员/UAC/服务环境、双进程安装事务、真实 EasyTier 网络和发布 CI。未运行针对安全缺陷的攻击或复现验证。静态分析确认上述具体缺口；完整平台验收和跨端生命周期验证仍属于上线前条件。

## 待确认项

- EasyTier 对凭据失效、已建立会话和控制面不可用的行为，以及两端的下一次签发、确认和撤销规则。
- Windows 标准安装与自定义目录的真实所有权、有效访问权、UAC、自启动及自更新权限关系；Linux 系统服务和数据目录的同等验收。
- 生产控制面证书信任、发布密钥托管及轮换、已发布工件不可变策略是否与部署实际一致。
- F6/F7 修复后的不同路径、多账户、重启和并发安装的正常事务测试与故障恢复验收。
