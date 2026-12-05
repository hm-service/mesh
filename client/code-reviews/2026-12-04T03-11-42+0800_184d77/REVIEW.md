# Rust 客户端代码审查

## 基线与范围

- 时间为 `2026-12-04T03:11:42+08:00`，分支为 `main`，提交为 `184d77982c18beec39e13c2caab34d5d596d7727`。审查开始时工作区干净。
- 上一轮基线 `4394705`，参见[审查](../2026-11-30T19-56-08+0800_439470/REVIEW.md)和[回应](../2026-11-30T19-56-08+0800_439470/RESPONSE.md)。查看审查记录历史、至当前提交的 50 个变更文件，并扫描当前 workspace 的职责、平台入口和安全边界。
- 本轮重点为死代码、无用中转及重复实现、安全设计，包含服务清单、探测、心跳和日志的 Rust 实现。前端仅核对对外字段的实际使用情况。沿用无需兼容旧版本协议或数据、保留 A/B 回滚的范围。
- 仅进行防御性静态审查、正常离线编译和已有非网络单元测试。未运行历史探针、网络服务探测、真实提权或部署。

## 结论

生产部署的首要阻塞仍是高权限启动和更新的信任边界。启动器提交的最终验证发生在覆盖旧文件之后，客户端启动前的安装权限校验也仍然是告警。新增服务探测扩大了控制面授权的范围，设备需要在授权失效时停止旧清单，约束可访问的目标及跳转，并设置跨轮次的全局资源预算。

可优先删除两处确有证据的冗余。面板发布结构里的心跳输入没有读取者，EasyTier RPC 常量表有未引用的历史项目。日志只需保留生产读取窗口可见的行。服务视图可随清单或结果变更按需更新，避免每次引擎事件都构建同一份内容。以上删减可保留正常端点、离线日志和必要的安全校验。

## 上轮逐项复核

| 上轮项 | 结论和证据 |
| --- | --- |
| F1 重置后旧请求 | 接受已成功完成重置的正常路径。`Control::unbound` 递增代次并清空连接，`reload_identity` 的失败及缺失分支调用它，首次保存清除孤立配置和凭据。[control.rs:91](../../crates/engine/src/control.rs#L91)、[run.rs:1010](../../crates/engine/src/run.rs#L1010)、[settings.rs:112](../../crates/engine/src/settings.rs#L112)。重置中途 IO 失败的多文件恢复语义仍需明确。新增服务清单没有进入同一个生命周期，本轮 F4。 |
| F2 提交字节未绑定 | **不接受完整关闭**。暂存件重验与字节限制成立，目标检查却在替换已完成、安装锁已释放之后，检查失败不保留旧启动器。本轮 F1。 |
| F3 安装信任失败仍执行 | **仍未关闭**。按槽重验清单和文件摘要且失败时阻止启动，值得保留。安装树权限告警继续放行，本轮 F2。[install.rs:1331](../../crates/launcher/src/install.rs#L1331)。 |
| F4 无效声明仍推进 | 接受 `Reject` 及服务端无声明时撤回。`Ignore` 仍保留之前的声明，回应明确将它作为保留手工重试的政策。应将允许保留的手动重试与当前自动授权在契约中分别描述，避免把当前发布的判断泛化为旧授权继续有效。[update.rs:384](../../crates/engine/src/update.rs#L384)。 |
| F5 交接早期失败恢复 | **部分接受**。Windows 的早期失败现在进入统一恢复，但 `Outcome::NotStopped` 也在此处被字符串化并进入恢复，丢失不可恢复的进程事实，本轮 F5。[install.rs:761](../../crates/launcher/src/install.rs#L761)、[install.rs:853](../../crates/launcher/src/install.rs#L853)。 |
| F6 安装/实例锁交接 | **维持未关闭**。普通启动锁只持到进程创建，实例锁取到的时刻未形成交接确认。接受需要真实多账户、UAC 和慢启动验收的理由，不能视为运行和安装互斥已由类型证明。[install.rs:668](../../crates/launcher/src/install.rs#L668)、[client/main.rs:127](../../crates/client/src/main.rs#L127)。 |
| F7 启动器版本与摘要 | 接受“只使用匹配摘要的版本记录”。`launcher.json` 记录同时包含版本与摘要，未知版本按现有设计仅可受控更新，仍不能据此承诺未知状态的严格单调性。[launcher/main.rs:89](../../crates/launcher/src/main.rs#L89)、[layout.rs:56](../../crates/install/src/layout.rs#L56)、[update.rs:315](../../crates/engine/src/update.rs#L315)。 |
| F8 资源预算 | 接受摘要实际字节限制及槽文件累计预算。没有本机慢盘故障证据时，不把针对可信文件的固定读时限当作上线条件。复制仍在引擎线程，另有新的网络探测总预算问题，本轮 F6。[artifact.rs:32](../../crates/install/src/artifact.rs#L32)、[install.rs:1230](../../crates/launcher/src/install.rs#L1230)。 |
| F9 仅启动器更新返回错误 | 接受。同步提交的成功结果用于合并手动更新答复，避免读取已清理声明再误判。[update.rs:1182](../../crates/engine/src/update.rs#L1182)、[run.rs:634](../../crates/engine/src/run.rs#L634)。 |

## 发现

### [P0][F1] 启动器最终工件校验晚于覆盖旧可执行文件

**位置** [update.rs:1102](../../crates/engine/src/update.rs#L1102)、[update.rs:1123](../../crates/engine/src/update.rs#L1123)、[update.rs:1133](../../crates/engine/src/update.rs#L1133)、[update.rs:1359](../../crates/engine/src/update.rs#L1359)。

引擎在持锁时重验数据根暂存件，这确实补上了下载结束到提交之间的一次检查。随后，替换函数将路径移动或复制并覆盖正式启动器，调用方释放安装锁后才验正式文件。复核失败只记录错误并清空安装版本摘要，没有保留或恢复旧文件。回应所说的“任一次不匹配旧启动器原样保留”仅适用于替换前分支。此结构无法保证正式路径只包含已认证的版本，也无法保证失败后保有可用启动器。

建议将复制和校验都在受控的安装目标侧暂存对象完成。对实际准备晋升的文件校验摘要、类型及权限，在持锁且全部条件通过后才原子提升。失败保持旧文件，在受保护的事务内更新版本和摘要。测试覆盖正常复制失败、校验不符和目标路径保留旧版本，保留下载阶段的早期校验。

### [P0][F2] 安装权限校验失败仍允许启动客户端

**位置** [install.rs:1322](../../crates/launcher/src/install.rs#L1322)、[install.rs:1331](../../crates/launcher/src/install.rs#L1331)、[install.rs:1334](../../crates/launcher/src/install.rs#L1334)、[install/lib.rs:32](../../crates/install/src/lib.rs#L32)。

选槽后重新验证清单签名和文件完整性已成为执行前必要条件。其后的 `verify_install_tree` 失败仍只告警，随后执行客户端。客户端看见权限问题再修复或退出属于进程启动后的行为。根安全文档的“任一检查失败即拒绝启动”需要区分权限检查的位置和实际结果。首次安装可通过可信安装上下文建立权限，普通启动与回滚仍需由可信安装树提供可验证的执行路径。[security.md:26](../../../docs/security.md#L26)

建议由受控安装事务在候选启动前建立并验证平台权限，普通启动、候选试启动和回滚统一要求验证成功。保留按正确顺序完成的内容完整性、权限和启动确认校验。受信路径缺失时显示明确的修复状态。真实 Windows 安装、UAC 及 Linux 受保护安装路径仍需平台验收。

### [P0][F3] 服务探测没有独立建立控制面授权及目标访问边界

**位置** [remote/lib.rs:91](../../crates/remote/src/lib.rs#L91)、[remote/lib.rs:154](../../crates/remote/src/lib.rs#L154)、[remote/lib.rs:538](../../crates/remote/src/lib.rs#L538)、[run.rs:817](../../crates/engine/src/run.rs#L817)、[services.rs:188](../../crates/engine/src/services.rs#L188)、[services.rs:238](../../crates/engine/src/services.rs#L238)、[服务约束](../../../docs/contract/server.md#L111)。

服务清单作为普通心跳响应中的反序列化结构进入执行队列。当前允许私网和回环明文控制连接，选择私网地址本身无法证明服务端身份或传输完整性。探测新增了设备持续对目标发起协议请求的权限，但客户端接收侧没有验证清单条目边界、声明适用的目标范围及 HTTP 跳转后的授权。发送方有 100 条、64 KiB 和字段约束，Rust 客户端只受整份心跳响应 1 MiB 限制。一个经认证且在明确网络范围内运行的诊断功能可以具有合理的访问权限，当前实现没有对通用或明文部署区分该能力的启用条件。

建议明确诊断授权主体、启用条件和目标网络范围，要求服务清单通过已认证控制面传输或具有独立可验证授权。按协议约束和目标网络策略校验初始目标、解析结果及每次 HTTP 跳转，独立限制清单数量、字段长度与错误处理。保持正常 TCP、游戏服务和 HTTP 探测设计，明确哪些地址和跳转由部署授权，拒绝超出授权的条目并记录可审计原因。根安全文档的信任根表也需补充控制面对设备自动探测的授权影响。安全结论限于代码中缺少这些边界，本轮未探测任何地址。[security.md:3](../../../docs/security.md#L3)

### [P1][F4] 服务清单和在途探测未随身份重置或换绑失效

**位置** [settings.rs:44](../../crates/engine/src/settings.rs#L44)、[settings.rs:69](../../crates/engine/src/settings.rs#L69)、[run.rs:725](../../crates/engine/src/run.rs#L725)、[run.rs:817](../../crates/engine/src/run.rs#L817)、[run.rs:1435](../../crates/engine/src/run.rs#L1435)、[services.rs:85](../../crates/engine/src/services.rs#L85)。

换绑和重置会停止原数据面、失效心跳结果并撤回更新授权，服务清单仍保留在独立内存状态中。其有效期、定时探测及上报 hash 均未被清除。正常换绑期间可继续展示和访问原控制面要求的地址，还会将旧清单摘要带到新绑定。旧探测结果的检查仅使用清单 hash，因此身份变化与同 hash 出现均不能表达任务作废。

建议把清单、探测结果和任务归属都绑定控制面身份代次。重置、换绑、撤回时统一令旧清单失效并停止排期，当前身份没有清单时上报空摘要。结果验收同时匹配身份代次及轮次，确保晚到结果不更新视图。控制面暂时不可用但身份仍有效时，保留或暂停诊断应由明确部署政策决定。

### [P2][F5] Windows 恢复入口丢失候选进程尚未确认停止的结果

**位置** [install.rs:264](../../crates/launcher/src/install.rs#L264)、[install.rs:761](../../crates/launcher/src/install.rs#L761)、[install.rs:851](../../crates/launcher/src/install.rs#L851)、[install.rs:873](../../crates/launcher/src/install.rs#L873)、[supervisor.rs:49](../../crates/launcher/src/supervisor.rs#L49)。

`Outcome::NotStopped` 明确表示候选可能仍在运行，分支注释也要求禁止回退。`run_locked` 却返回与其它安装错误一样的字符串，`run` 对所有错误调用恢复。Windows `recover` 只观察实例锁，如果候选尚未取得该锁，或者其进程运行事实与锁生命周期不一致，便无法证明候选已经停止。Linux 常驻路径保留结果分类，不能以它的处理证明 Windows 路径遵守相同条件。

建议将失败原因和是否允许恢复保留到事务出口，用进程观察结果决定恢复，而非用实例锁观测代替停止确认。早期包读取失败可恢复可信旧槽，候选停止未确认则直接返回明确错误。保留类型化结果的两个不同结局，验证故障分类及恢复决策，不需要环境中制造真实卡死进程。

### [P2][F6] 探测轮次的并发与超时没有形成全局预算

**位置** [services.rs:69](../../crates/engine/src/services.rs#L69)、[services.rs:85](../../crates/engine/src/services.rs#L85)、[services.rs:112](../../crates/engine/src/services.rs#L112)、[services.rs:169](../../crates/engine/src/services.rs#L169)、[services.rs:199](../../crates/engine/src/services.rs#L199)、[services.rs:251](../../crates/engine/src/services.rs#L251)、[run.rs:1435](../../crates/engine/src/run.rs#L1435)、[探测时序契约](../../../docs/contract/client.md#L133)、[清空清单契约](../../../docs/contract/device-api.md#L69)。

清单变化时 `apply` 将期限设为当前时间，即使上一轮已开始。`spawn_probe` 对每轮创建独立线程，8 是单轮分批并发上限。清单在异步执行期间反复变化时可并行存在多轮，逆序返回的同 hash 结果也无法与新轮区分。TCP 和 UDP 在开始按秒计的操作前执行阻塞解析，2 秒不覆盖完整单目标处理。单轮等待每个分批线程完成，阻塞可延迟整个轮次。清空清单按契约传回空分组，应用后仍会创建空线程，`finish` 又每 5 秒安排同样的空任务，成功清空也无法停掉这些无工作轮次。

建议采用单一探测调度所有者、跨轮次全局并发预算、可失效的轮次 id 和有界工作队列。清单为空应保留正确的视图与摘要但停掉排期。有在途工作时仅登记最新待生效轮次，取消或有界等待旧工作结束，旧结果无法恢复排期。单目标时限包含解析、连接和协议，整轮另外有统计和预算。对 A→B→A、清空、解析超时与线程创建失败用纯状态或可控依赖验证。

### [P2][F7] HTTP 与 UDP 探测存在不准确的在线判定

**位置** [services.rs:212](../../crates/engine/src/services.rs#L212)、[services.rs:230](../../crates/engine/src/services.rs#L230)、[services.rs:238](../../crates/engine/src/services.rs#L238)、[探测状态契约](../../../docs/contract/client.md#L135)。

HTTP 的 `Ok(response)` 一律标为在线。但本地锁定的 ureq 2.12.1 的 `Request::call` 将 `>=400` 转成 `Error::Status`，没有可继续跳转的最终 3xx 等响应仍可能作为 `Ok` 返回。契约要求仅 2xx 在线。跳转上限错误则由 ureq 归传输，应独立描述是否保留最后收到的状态。UDP 使用 `recv_from` 但忽略对端，仅按响应格式计在线，不能确认应答来自配置的目标。两种结果都影响面板对真实服务可用性的判断。

建议基于实际最终状态码分类 HTTP，单独表达超时、无可接受后继跳转和编号有效的非 2xx 响应。UDP 验证对端与本轮选定目标一致，并按解析后的地址族建立套接字。保留协议响应内容的正常校验，在可控纯单测中检查状态分类与对端匹配。

### [P3][F8] `Published.beat` 没有消费者，服务视图在无关引擎事件中重复构造

**位置** [views.rs:65](../../crates/engine/src/views.rs#L65)、[engine/lib.rs:36](../../crates/engine/src/lib.rs#L36)、[run.rs:714](../../crates/engine/src/run.rs#L714)、[run.rs:1141](../../crates/engine/src/run.rs#L1141)、[services.rs:127](../../crates/engine/src/services.rs#L127)、[panel/router.rs:323](../../crates/panel/src/router.rs#L323)。

全仓 `git grep` 确认 `BeatInput` 只定义、导出和构造，没有读取 `Published.beat` 的生产或测试调用者。真实心跳已通过 `beat_request` 独立取样。每次发布面板快照仍为此读取凭据 id、复制版本、清单摘要并克隆配置摘要。服务视图同样在每条引擎消息后完整重建，尽管唯一生产读取方式是面板的服务端点，实际变化只在清单或结果更新。

建议删除 `BeatInput`、`Published.beat` 及多余导出和构造，真实心跳字段和快照配置摘要仍按现行语义取样。服务视图随自身状态变化生成可共享快照，无关事件只复用既有视图，保留分组顺序、轮次时间和探测结果。当前 `StateCell` 的读者已共享 `Arc<Published>`，无需引入另一套全局发布机制。

### [P3][F9] EasyTier RPC 常量表保留未使用的 Go 对照项目并屏蔽整模块 dead code 检查

**位置** [wire.rs:1](../../crates/etrpc/src/wire.rs#L1)、[wire.rs:11](../../crates/etrpc/src/wire.rs#L11)、[wire.rs:72](../../crates/etrpc/src/wire.rs#L72)。

`wire.rs` 的说明要求与历史 Go 原型同步，并为未使用的登记项允许全模块 `dead_code`。全仓匹配只找到 `WIRE_VERSION` 和 `URL_FIELD_URL` 的声明，注释所谓错误报告也没有引用。现有 RPC 消费的包类型、字段号、超时及 NAT 类型映射另有真实调用，不能一起删掉。把历史登记表留在编译模块会掩盖未来真正遗留的协议代码。

建议移除这两项及模块级 `allow(dead_code)`，保留实际解码/编码使用的常量和现有向量测试。开发时如需注明当前 EasyTier 约束，使用构建版本或现行契约。删除已不可用 Go 路径的同步要求，避免重建第二份无消费者登记表。

### [P3][F10] 日志内存队列容量超过所有生产读取路径的上限

**位置** [log.rs:26](../../crates/engine/src/log.rs#L26)、[log.rs:129](../../crates/engine/src/log.rs#L129)、[log.rs:142](../../crates/engine/src/log.rs#L142)、[log.rs:159](../../crates/engine/src/log.rs#L159)、[panel/router.rs:396](../../crates/panel/src/router.rs#L396)、[client/main.rs:234](../../crates/client/src/main.rs#L234)。

`logs` 最多读 200 行，`events` 也是在最近 200 行中筛选，唯一生产接口都无法看到更旧的 824 行。容量 1024 仅被内部测试验证。缩减到实际生产读取窗口可以等效减少内存持有，事件筛选顺序与相邻重复行合并保持现状。磁盘历史与 headless 文件随读仍有真实使用者，应保留。`Log` 的注释还描述内存与磁盘“同时进入”，实际代码优先写内存、磁盘失败时继续展示，这是有价值的降级，应据实更新文档。

建议用同一保留窗口表示队列容量及 API 合理上限，保留先筛选后截断的规则。若未来需要扩大事件搜索窗口，应显式定义并测试可观察结果。磁盘审计用途和内存面板用途可继续沿同一脱敏入口，分别记录持久写入失败的诊断状态。

## 待确认与验证

- 没有将跨平台 `cfg` 分支、仅测试开放的现有注入入口、磁盘日志轮转或执行前第二次校验列为死代码。安全优先级依据上述实际防护缺口，平台特定行为和生产发布密钥管理不由本次离线构建保证。
- 根安全文档已说明发布签名的 CI 信任边界。本轮未验收实际密钥托管、私网 HTTP 的认证路径、凭据过期和 EasyTier 数据面行为。未经独立确证的假设不计作新增发现。[security.md:10](../../../docs/security.md#L10)

| 本机 Windows 离线验证 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过。 |
| `cargo test --workspace --locked --offline --no-run` | 通过，完整 workspace 测试目标编译。 |
| `cargo test -p mesh-install -p mesh-state -p mesh-text --lib --locked --offline` | 通过，安装 48、状态 19、文案 14，共 81 项。 |
| `cargo test -p mesh-engine --lib --locked --offline log::tests` | 通过，6 项。 |
| `cargo test -p mesh-engine --lib --locked --offline services::tests::a_new_list_resets_results_and_schedules_a_round -- --exact` | 通过，1 项纯状态测试。 |

本轮共执行 88 项已有单元测试，0 失败。未运行网络相关全套测试、Linux 真机/systemd、Windows UAC、并发安装及线上验证。未运行安全问题复现。本轮只新增审查记录，未提交 Git。
