# 客户端审查回应

- 审查记录：[REVIEW.md](REVIEW.md)（基线 `a21202b`，2026-11-30T16:27:27+08:00）
- 回应时间：2026-11-30T19:10+08:00
- 本回应只改源码与文档；发版与线上替换另按指令执行。

## 上轮复核项的收束

| 上轮 | 本轮 | 依据 |
| --- | --- | --- |
| F1 控制面 TLS | 不变（部署取舍） | `settings` 与 `remote` 现在共用同一个 `Endpoint`：非回环必须 https，私网/回环允许 http 仍是明确的部署前提 |
| F2 安装信任 | 本轮 F4 一并收紧 | 写路径必须持真实写锁；只读启动不再经过带副作用的 `prepare` |
| F4 供应链（`--clobber`） | 未动 | 仍是「补包发新版本号」的人工约定（`AGENTS.md` 的发行约定） |
| F6 根目录与锁 | 本轮 F4 一并收口 | 锁仍在安装根；`Owner` 的可选锁删除，只读启动改用 `Lock::acquire_existing` 独占同一把锁 |
| F8 凭据失效 | 不变 | 恢复调度不看凭据有效期，理由同上一轮：控制面与 EasyTier 的失效策略未定 |
| F9 资源预算 | 本轮 F3 一并修完 | 归档只扫一遍；所有入口在求摘要之前先过字节上限 |
| F12 文案 | 本轮顺手清完 | `launcher.text.bad_package` 与文档里「offer / 已试过 / 待装包摘要结论」的旧说法全部删除，术语统一为「发布声明」 |

## 逐条回应

### [P1][F1] 两套更新协调模型已经出现正常业务语义漂移 —— 已修

两种产物（客户端包、启动器）现在用同一组概念表达，各自只留一份：`Declaration`（版本、摘要、地址、说明、自动策略）、`Artifact`（无 / 已校验暂存 / 已提交待交接 / 失败）、`Grant`（无 / 手动 / 自动）、`DownloadTask`（代次 + 版本 + 摘要）。`tried`、`pending`、`auto_tried` 全部消失；`installed_sum` / `installed_version` 保留，但语义收窄成一条本地事实——「盘上那份启动器是哪一份」（启动时读一次、替换成功后更新），只用来判「同一份就不必再下发」与「不比盘上的旧」，不再参与授权。

逐条对应审查列出的漂移：

| 问题 | 现在 |
| --- | --- |
| 启动器 `tried` 的摘要判重早于策略判定，手动→自动不刷新 | 判重只按版本与摘要；同一份重新下发只刷新地址、说明与策略，工件与授权不动 |
| 撤回只清 `pending`，下载线程里的 `replace_launcher` 直接改安装树 | 后台线程只下载、校验、`chmod`，结果以 `LauncherResult` 回引擎；原地替换（`commit_launcher`）在引擎线程持 `install.lock` 执行，提交前按**当下的声明与授权**再确认一次。撤回或换声明之后收到的旧任务结果一律删文件、不提交 |
| 身份变化只清客户端包状态 | `withdraw_releases()` 一次作废两份声明、授权与工件；删除配置（`reset_config`）走同一入口 |
| `try_apply` 持锁提交失败时清 `intent` 却保留 `auto_tried` | 提交失败保留 `Staged` 与 `Grant`，下一拍只重试提交；交接失败保持 `Committed{error}` 与授权。自动授权只在策略关闭或内容失败用完时撤销 |
| Linux 无意图时不准备包，与注释矛盾 | 保持既定策略（Windows 收到声明即预取，Linux 等授权），`prepare_package` 只判「该不该准备」、`advance_package` 按授权决定是否起任务，注释与状态机一致 |

保留：单飞下载、两类重试政策（传输满 10 次静默 10 分钟、内容累计 5 次停手）、旧任务消息隔离、签名与版本/摘要验证、安全落盘、客户端退出交接。

### [P2][F2] core 重试调度有多个事实来源 —— 已修

`revive`、`revive_attempt`、`core_halted`、`halted_until`、`last_core_started_at` 五个字段收成 `Recovery`：

```text
Recovery { plan: Idle | RetryAt(Instant) | CooldownUntil(Instant), input: Option<CoreSpec>, attempt: u32, last_ready: Option<Instant> }
```

- 计数与就绪时刻只在 `Recovery` 的转换里变（`observe / reset / converged / ready / fail / retry_now`），引擎其它地方只读。
- 同步启动失败、异步 `StartFailed`/`Exited` 统一走 `core_failed()`，不再有两套档位；`revive_core` 不再用 `revive.attempt + 1` 另算一次。
- 初次按磁盘配置启动失败也有排期：`ensure_core_or_report` 失败即 `core_failed()`，控制面不可达时 `next_deadline` 仍有 core 的期限。
- 排期纳入「能不能重启」：`ensure_core` 先 `observe(desired)` 再判 `allows(now)`，同一份输入未到期或挂起时，心跳与启动都不能抢跑；挂起只能由期限到点或 `Cmd::Reconnect` 结束。
- 区分新输入与恢复：规格变了（新配置、新身份、新凭据、改名）计划作废立即收敛；原样再来一次只等排期。`rebind` 用 `reset()`，排期、档位、挂起、就绪时刻、输入一起清（原实现漏了挂起与已有 `revive`）。
- 输入不成立（缺凭据、配置读不出）不算启动失败：返回 `CoreFailure::Input`，只写 fault 与日志，不烧重试次数。
- 保留 30 秒固定间隔、10 次一轮、10 分钟挂起、60 秒健康判断、「旧实例没停就不建第二个」。

快照的 JSON 形状没有变化（面板能看到的仍然只有 `status` 与 `lastError`），因为原本就没有「重试档位」这种展示字段。

### [P2][F3] 安装工件被完整扫描两次 —— 已修

`unpack_package` 只打开归档一遍：同一次解包里判条目名、条目类型、重名、条目数、清单字节、声明字节、解压后字节与时限，窗口预算 `window_log_max = 26` 只有一处构造，首遍遗漏随之消失。

- 解到 `<安装根>/bin/.staging`（与候选槽同一文件系统），清单也在这一遍读出；`verify(staging, manifest)` 按最终落盘的文件集合核对，再确认 `current` 不等于候选槽，`remove_dir` 候选槽 + `rename` 提升。
- 失败只删暂存目录，候选槽一个字节不动；下一次事务开解包前先删残留的固定暂存目录（有界清理）。
- 哈希之前过字节闸：`apply_pending` 在 `pending_digest`/`sha256_file` 之前先 `check_package_bytes`，`run()` 与 `install()` 保留同一道 200MB 闸。
- 语义变化一处并已写进文档：候选槽清空时机从「解包之前」变成「提升之前」。好处是中断之后候选槽要么是旧的完整内容、要么被清空而尚未提升，坏包与半包都不会写进候选槽。

### [P2][F4] 安装所有权对象混合只读启动与写事务 —— 已修

`Owner` 的可选锁删除，拆成两个类型：

| 类型 | 语义 |
| --- | --- |
| `State` | 只读：输入 `current` 与两槽验证结果，输出已选槽或无可用槽；无副作用 |
| `Tx` | 构造成功即持真实 `install.lock` 写锁，字段无 `Option`；修复 `current`、装包、消费待装包、删旧槽只能是它的方法 |

`own`/`own_with_key` 在锁被占或安装根不可写时立即失败并给出原因，不存在「无锁继续写」。`.write-probe` 删除，写安装根的 IO 错误统一按权限分类（`PermissionDenied` 提示需要管理员权限并附系统原因）。公共事务规则 `advance(Job::{Pending, Package})`：选槽 → 修 `current` → 消费待装包或装显式包 → 拉起候选并确认 / 拉起当前槽，产出 `Running / Failed{fallback} / NotStopped`；Linux supervisor 与显式安装入口共用这一条，只差 `Job` 取值。

只读安装根的启动语义保留：可写时用写事务（顺带修 `current`），不可写时用新增的 `Lock::acquire_existing` 以只读句柄独占同一把锁再拉起，锁文件不存在或读不出来才退化为无锁只读启动——这是唯一残余窗口，代码注释与 `docs/contract/updates.md` 都写明。实例锁在 `client_running` 里仍是观察，互斥改由 `install.lock` 提供。

### [P3][F5] Engine 内部各领域缺少窄状态与操作边界 —— 已修

F1 与 F2 已经把两个最大的跨域写者收成单一状态与单一转换入口：更新只有 `UpdateState`（两份声明 + 工件 + 授权 + 任务代次），恢复只有 `Recovery`（三态计划 + 唯一计数）。本轮把剩下的三块也各自收成模块，字段私有，只有本模块的转换能改；`Engine` 上留的是领域句柄，读经方法、写经转换：

| 模块 | 类型 | 转换入口 |
| --- | --- | --- |
| `control.rs` | `Control`：绑定、请求代次、在途状态、退避档位、最近成功时刻 | `begin / succeeded / failed / delay / rebind` |
| `identity.rs` | `Identity`：`client.json`、配置提示、身份摘要；连同 `AuthMode`、`CredentialState`、`Loaded` | `reload / adopt / save / clear / discard / refresh` |
| `views.rs` | `Observation`（地址、版本、网络名、STUN、连通）、`Fault`（错误行） | `ready / stopped / reset / stun / reachable`、`note / block / unblock / clear` |
| `autostart.rs` | `State`：任务在不在、注册失败的原因 | `registered / failed / observed` |

- `Control` 收掉 `run.rs` 里散着改的三件事实（`gen`、`failures`、`due`），`api` 并进来——它正是「当前绑定到哪个控制面」。退避算法随它一起搬走，`connect_backoff` 不再是 `run.rs` 的公共函数。
- `Identity` 收掉 `client`/`hints`/`identity` 三个字段与各自的写点：身份摘要只在 `Identity::refresh` 里算，`settings.rs` 不再逐个删文件、也不再自己拼错误文案。
- `views.rs` 只做派生：`publish` 挪回 `run.rs`（它先 `settle`，那是收敛不是展示），快照只从 `Observation` 与 `Fault` 取值，不反向修改领域状态。
- 顺带按审查末尾的建议把 `CredentialState::Held(String)` 收成 `Held`：那个 id 在生产里从未被读，上报只有「空串 / `none` / `Loaded(id)`」三种形状。

### [P3][F6] 启动配置职责跨主程序与引擎分布 —— 已修

主程序不再打开 Store：只定位安装根、数据根与版本，建出数据根，取实例锁（已在跑就唤醒面板），然后把命令行覆盖项与服务形态一起交给引擎（`StartupInput { server_url, hostname, desktop }`）。

引擎在**唯一一次** `Store::open`（含 `config/` 权限收紧）与安装根检查之后、起网络与 core 之前调 `startup::prepare`：读已有 `client.json`、合并命令行覆盖、校验地址、换代时删掉上一代 `config.toml` 与 `credential.json`、写回 `client.json`；失败写一条 ERROR 并返回 `StartupBlocked`，进程非零退出。

语义保持：桌面无配置仍停设置页（`prepare` 返回 `None`，引擎照常起）；headless 无配置仍失败；只给设备名、只给地址、都给都按已有值合并，`created_at` 与身份私钥不变；都不给不写盘。`crates/client` 不再依赖 `mesh-state`（`dependency_direction` 同步更新）。

验证：`startup::input_tests` 七项——首次桌面、首次 headless、二次只设备名、只地址、都给、都不给、Store 打不开只报一条；引擎用例合计 148 项。

遗留一处：引擎运行时仍会 `reload_identity()` 从盘重读一次 `client.json`，那是「磁盘被外部改动」的发现入口，不属于安全初始化重复。

### [P3][F7] 控制面 URL 解析存在两份手写实现 —— 已修

`mesh-remote` 新增 `Endpoint`：`parse / as_str` 是唯一的语法入口，scheme、authority、主机名规范化、IPv6 括号、端口范围、末尾斜杠、明文政策（http 只放行 localhost、127/8、RFC1918、`::1`）都在这一处。

- `settings.rs` 的 `normalize_server_url` 只剩「调 `Endpoint::parse` + 五类错误映射到原有文案」，手写拆分（`bare_host`、scheme/authority 切分）全部删除。
- `Client::new` 经同一解析器并保存规范化地址；`check_plaintext` 删除，重定向仍为 0。
- 行为收紧（已写进文档）：非 http(s)、带 userinfo、带查询或片段、端口越界现在都拒绝——此前 `Client::new` 对非 http scheme 只是跳过明文检查。

## 验证

本机 Windows（cargo 1.100.0）与 WSL Linux 各跑一遍整仓：

| 命令 | Windows | Linux（`/tmp/mesh-verify`） |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 通过 | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 | 通过 |
| `cargo test --workspace` | 全部通过（415 项）：engine 148、launcher 57、install 47、panel 42、etrpc 27、remote 24、client 19、state 19、text 14、core 8+8、依赖方向 2 | 全部通过（419 项；`install` 与 `state` 的 unix 分支另有增量） |

Windows 上的核心恢复用例用 `mesh-core` 的 `fake_core` 夹具，需要先 `cargo build --examples -p mesh-core`。

实机：`2026.11.30-5` 发布之后，三台设备（两台 Windows，装在 `Program Files` 下；一台 Linux）经同一条发布链路自动升级并从冷启动恢复在线，覆盖「下载 → 校验 → 装进候选槽 → 拉起确认 → 提交 `current`」整条路径。

未做：systemd 服务接管的长跑与重启验证；其余设备仍是手动档，没有升级演练。

## 遗留

- 仍未关闭（见上表）：F1 服务端 TLS——私网与回环的明文是明确的部署取舍；F4 供应链——`--clobber` 仍是「补包发新版本号」的人工约定；F8 凭据失效——控制面与 EasyTier 的失效、轮换、离线保留策略未定。
- 术语与文档：`docs/contract/updates.md`、`docs/security.md`、`docs/contract/client.md`、`client/MODULES.md`、`client/docs/states.md`、`client/docs/flows.md` 都按当前实现改过（`bin/.staging`、提升前清空候选槽、`install.lock` 在安装根、只读占锁的残余窗口、发布声明）。`offer_update` 重命名为 `declare_package`。
