# 模块划分（cargo workspace）

十个成员：八个库 crate、两个二进制，整个 workspace 就是 `client/`。

## 1. 形状与依赖图

```
client/
  Cargo.toml            # [workspace] + [workspace.dependencies]
  .cargo/config.toml    # musl 目标用 musl-gcc
  frontend/             # pnpm + Vue 3 的面板前端，dist 在编译期嵌进 panel
  crates/
    text/               # mesh-text      语言清单、get/format、id 常量（唯一无内部依赖的模块）
    install/            # mesh-install   安装根形状、版本、失败计数、清单与签名、两个锁、平台名、安装树权限
    state/              # mesh-state     config/ 下的身份与配置（含 config.toml 提示字段）
    remote/             # mesh-remote    设备面 HTTP + 签名 + 凭据解封
    etrpc/              # mesh-etrpc     core rpc portal：帧 + 手写 protobuf + 三个查询
    core/               # mesh-core      easytier-core 子进程托管（Job、输出泵、就绪探测）
    engine/             # mesh-engine    状态机（唯一可变状态的拥有者）
    panel/              # mesh-panel     本地面板 HTTP + 嵌入前端
    client/             # mesh-client    bin mesh-client(.exe)：进程形态、托盘、headless
    launcher/           # mesh-launcher  bin mesh(.exe)：槽位安装、启动确认、常驻监督
```

```mermaid
graph TD
  text["mesh-text<br/>无内部依赖"]
  client["mesh-client<br/>bin: mesh-client(.exe)"] --> engine["mesh-engine"]
  client --> panel["mesh-panel"]
  client --> install["mesh-install"]
  panel --> engine
  panel --> etrpc["mesh-etrpc"]
  engine --> install
  engine --> state["mesh-state"]
  engine --> remote["mesh-remote"]
  engine --> core["mesh-core"]
  engine --> etrpc
  state --> install
  remote --> install
  core --> etrpc
  launcher["mesh-launcher<br/>bin: mesh(.exe)"] --> install
  install --> text
  state --> text
  remote --> text
  etrpc --> text
  core --> text
```

图上只画已经接上的边；`mesh-text` 对每个 crate 都是允许的（见第 2 节）。
函数签名以代码为准，本文只写职责、状态归属与不再变动的边界——把签名抄进文档只会多一份会漂的副本。

## 2. 依赖方向（硬规则）

除 `mesh-text` 以外，允许的边只有上图那几条，其余一律禁止：

- `mesh-text` 是唯一不依赖 workspace 内部 crate 的基础模块；`mesh-install` 只依赖它（第三方库之外）。
- 其余九个成员都可以依赖 `mesh-text`（文案从语言清单取），`mesh-text` 不依赖任何人。
- `mesh-state` / `mesh-remote` / `mesh-etrpc` / `mesh-core` 是叶子能力，**不得**依赖 `mesh-engine`、`mesh-panel`、`mesh-client`。
- `mesh-engine` 不得依赖 `mesh-panel`、`mesh-client`（引擎不知道面板与进程形态存在，退出通过注入的 `Shutdown` 句柄）。
- `mesh-panel` 不得依赖 `mesh-client`；`mesh-client` 是唯一知道「线程怎么排、托盘在哪」的地方。
- `mesh-state` 与 `mesh-remote` 之间不互相依赖（密钥由引擎从 `state` 取出后传给 `remote`）。
- 禁止出现用途不明确的通用模块（`common`、`util`、`types`）。

规则由 `crates/client/tests/dependency_direction.rs` 在编译期核对，不靠人记。

## 3. 逐个 crate

### 3.0 `mesh-text`

**职责**：文案。`lang/chinese.lang` 与 `lang/english.lang` 是全部用户可见文本（含日志与错误说明）的唯一来源，代码里只引用 `id` 常量。格式与新增流程见 [../docs/i18n.md](../docs/i18n.md)。

**拥有的状态**：首次调用时装载一次的只读表（`OnceLock<HashMap<&'static str, &'static str>>`）。当前只装载中文；英文清单已嵌入并参与测试，不参与运行。

**依赖**：无。

### 3.1 `mesh-install`

**职责**：安装根目录的磁盘事实。两个二进制都要用：布局与路径常量、版本号比较、失败计数、清单解析与签名、两个锁、安装树的权限判据，各自只有这一份实现。

**拥有的状态**：无内存状态。`Failures` 是 `.update-failures.json` 的读写视图（同一版本连续失败 2 次即停手，最多保留 5 个版本）；`Lock` 是 OS 锁句柄（进程退出即释放），锁哪个文件由调用方给——客户端用 `instance.lock`，启动器与客户端提交安装包用 `install.lock`。

**依赖**：`mesh-text`、`fs4`（Windows 的 `LockFileEx`、Unix 的 `flock`）、`serde`/`serde_json`（清单与 `launcher.json`）、`ed25519-dalek` 与 `sha2`/`hex`（只给 `signing` 与 `artifact`）；Windows 加 `windows-sys`（DACL），Unix 加 `libc`（有效用户 ID）。权限判据放在这里而不是 `mesh-state`，因为启动器要它，而启动器不该为这一个判据拖进整个状态模块。

**要点**：

- 版本号形如 `YYYY.MM.DD-N`，按 `(YYYY, MM, DD, N)` 的数值元组排序；其它形状不可排序。
- 清单 `version.json` 有 64 KiB 上限；字段缺一即解析失败，解析即校验合法域。
- 两段签名：`MESH3` 签整包，`MESH4` 签清单。签名字符串与控制面 `signing` 包逐字节相同，两端各有一对固定向量单测钉住。
- 签名放在这里而不是 `mesh-remote`：启动器要验清单签名，它不能依赖那条会拖进 `ureq`、`serde`、`rand`、`httpdate` 的线。
- `atomic_replace` 只 flush 不 fsync，因此只承诺「进程中断可恢复」（见 [../docs/contract/updates.md](../docs/contract/updates.md)「持久性」）。
- `read_version` 与 `Failures` 必须同时被客户端与启动器使用：「不比当前新不装」和「同版本失败两次就停手」在两侧都要判，重复实现迟早会分叉。
- `verify_install_tree` / `ensure_install_tree` 是安装树信任的唯一入口：启动器在 exec 之前按路径能力二选一——写事务路径调后者（先收紧再校验），只读普通启动调前者（只校验），不合格即拒绝启动；执行前还按名字把这一槽的清单与文件集合再验一遍（选槽与执行之间目录仍可写）。客户端在启动时调后者。判据与取舍见 [DESIGN.md](DESIGN.md) 第 5 节。

### 3.2 `mesh-state`

**职责**：`config/` 下的身份与配置。是这几件事的唯一入口：`client.json`、`client.key`（Ed25519 seed，缺失即生成、0600）、`secure.key`、`credential.json`、`config.toml`（字节 + 提示字段）。打开数据根（`Store::open`）时顺手把 `config/` 的权限收紧，**收紧失败即打开失败**：能打开就意味着这个目录已经只对受信主体可写。正常启动只在引擎里打开一次，主程序不直接打开数据根。

**拥有的状态**：`signing_key` 与 `secure_key` 的内存缓存（各一把 `Mutex`）。只有它们需要缓存，因为「读不到就生成」必须是原子的——两个线程同时走到生成分支会互相覆盖。其余一律每次读文件，磁盘是唯一事实来源。

**依赖**：`mesh-install`（`atomic_replace`）。

**要点**：`config.toml` 只解析出控制台要用的提示字段（主机名、地址、网络名、`network_secret`、加密算法），解析失败给零值，不影响启动；身份判据只看 `[network_identity]` 里的 `network_secret`。

### 3.3 `mesh-remote`

**职责**：设备面 HTTP。心跳的组装与 Ed25519 签名（公钥就是设备身份）、响应结构、错误码与 `Date` 头偏差、整包下载（带上限），以及凭据解封。

**拥有的状态**：无。签名原文（`MESH2` 开头、十行）在 `signing_string` 里现拼，字段顺序写死并有单测。

**依赖**：`mesh-install`（平台标识与发布签名）。

**要点**：

- 发布签名子模块只是 `mesh_install::signing` 的转出口：实现在 `mesh-install`，引擎经 `remote::signing` 调。
- 凭据封装解封：X25519 临时密钥 + BLAKE2b 派生 + XChaCha20-Poly1305，收件人用设备自己的 Ed25519 身份私钥换算。格式与控制面 `app/seal.go` 逐字节相同，有一对固定向量钉住两端（Go 封、Rust 解）。放在这里而不是 `mesh-state`：它是线上格式，`state` 只管磁盘。
- 解封失败即本次下发作废，不回落明文。
- 心跳响应没有 204：控制面对没有变化的心跳回 `200` 与空对象，客户端只有一条解析路径。

### 3.4 `mesh-etrpc`

**职责**：core 的 rpc portal。裸 TCP 帧、手写 protobuf 字段读写、三个查询（`ShowNodeInfo`、`ListPeer`、`ListRoute`）、分片重组、超时。这个 crate 是升级 EasyTier 时唯一要改的地方，字段号以现行的 EasyTier RPC 定义为准，由 `crates/etrpc` 的测试向量固定。

**拥有的状态**：只有 `transaction_id` 计数器（`AtomicI64`，从 1 自增）。每次查询一条短连接，不留长连接——留长连接要处理 core 重启后连接已死与分片按事务号归并，而查询是毫秒级。

**依赖**：`mesh-text` 与 `thiserror`，其余是 `std::net` + `std::io`。

**要点**：每代 core 换一个回环空闲端口——默认的 `15888` 常被其它位置运行的 EasyTier 占用，查询会读到别的节点。

### 3.5 `mesh-core`

**职责**：`easytier-core` 子进程。定位（只认与主程序同目录的 `easytier-core`，结果固定为绝对路径）、启动（参数 + 环境变量）、逐行输出转交、软停/强杀、Windows Job 对象、就绪探测（`ShowNodeInfo` 轮询 500ms、上限 25s）、代次计数。

**拥有的状态**：`Child` 句柄、pid、当前代次、rpc 地址、Job 句柄。**这些都不离开 core 线程。**

**依赖**：`mesh-etrpc`（就绪探测要 `NodeInfo`，避免两处定义）、`windows-sys`（Job）/ `libc`（进程组信号）。

**要点**：

- 停止分两步：软停最多等 5s，不到就强杀，再等 3s。Windows 的软停是 `taskkill /PID x /T`，命令本身失败立即改用 `/F`。
- `--rpc-portal` 与 `--rpc-portal-whitelist` 的环境变量覆盖（`MESH_RPC_PORTAL` / `MESH_RPC_WHITELIST`）、两把私钥走环境变量不进命令行——这些行为一条都不能改。
- 单行输出有上限，超长行截断后继续排空管道：core 的 panic backtrace 能让管道写满、进程卡死。

### 3.6 `mesh-engine`

**职责**：状态机，也是唯一可变状态的拥有者。状态与快照类型在 crate 根，其余按职责分模块：`run`（事件循环、期限合并、领域转换的调用点与对外发布）、`control`（控制面绑定、请求代次、在途状态与退避）、`identity`（`client.json`、配置提示与凭据的读写事务）、`sync`（配置应用与 401 分类）、`settings`（设置页的两个动作）、`update`（发布声明、下载任务、交接、启动器替换）、`views`（快照、观测与错误行）、`log`（logbook）、`coreline`（core 输出改写）、`redact`（日志脱敏）、`clock`（本地时间与 Unix 秒）、`autostart`（`cfg(windows)`）、`startup`（启动闸门与启动输入）。

**对外**只有一个入队点 `Cmd`：心跳结果（带代次与运行时观测）、core 事件、STUN 结果、下载与启动器替换结果（各带任务代次）、设置/重置/应用更新/重连等用户动作，以及「重读一次自启状态」这条只读查询（各带一次性回复通道）。对外发布的是只读视图：快照、心跳线程要用的三个参数、core 的 rpc 地址与代次。

**拥有的状态**：全部，按领域各自成一个小类型，字段私有，只能经该类型的转换改变：

| 领域 | 类型 | 谁能改 |
| --- | --- | --- |
| 控制面 | `control::Control`（绑定、请求代次、在途状态、退避档位、最近成功时刻） | `begin / succeeded / failed / delay / rebind` |
| 身份 | `identity::Identity`（`client.json`、配置提示、身份摘要） | `reload / save / clear / discard / adopt / refresh` |
| core 恢复 | `Recovery`（三态计划、唯一失败计数、最近就绪时刻） | `observe / reset / converged / ready / fail / retry_now` |
| 更新 | `update::UpdateState` + `LauncherState`（两份声明、工件、授权、任务代次） | 各产物的声明与授权转换 |
| 展示事实 | `views::Observation`（地址、版本、网络名、STUN、连通）与 `views::Fault`（错误行） | `ready / stopped / reset / stun / reachable`、`note / block / unblock / clear` |
| 自启 | `autostart::State`（任务在不在、注册失败原因） | `registered / failed / observed` |

进程实例（`CoreRun`）、下载任务代次与启动器槽位状态直接留在 `Engine` 上。**没有一个字段被 `Mutex` 保护**，因为只有引擎线程读写；对外只发布只读副本。

**要点**：

- `config_hash` 现读现算（外部改坏 `config.toml` 也能被发现），`credential_id` 取 core 实际加载的那张，`app_version` 固定。
- `credential_id` 只在引擎线程写（写点是 core 就绪与停止事件），心跳线程只读。提前报刚写盘的那张会让控制面吊销正在用的旧凭据。
- 心跳结果带代次：换控制面或重连之后，旧代次的结果直接丢弃，不改状态、不落盘。
- 启动只开一次安全 Store：`spawn` 打开 `config/`、读取已有配置、把命令行覆盖项合并并落盘，之后才起网络与 core。无配置的 headless 在这里按启动失败拦下；桌面形态停在设置页。

**依赖**：`mesh-install`、`mesh-state`、`mesh-remote`、`mesh-core`、`mesh-etrpc`。

### 3.7 `mesh-panel`

**职责**：本地面板。回环监听（11020 起顺延 20 个）、`Host` 与同源 guard、静态资源与 SPA 兜底、九个 `/api` 路由加 `GET /`、把会改状态的方法转成 `Cmd` 并等回复、仪表盘的 core 查询（带缓存）与节点行拼装、日志内存队列读取。

**拥有的状态**：监听 socket、仪表盘查询缓存（条目记着它属于哪个 core 实例，即 rpc 地址加代次）。除此之外什么都没有——面板不缓存快照，每次从引擎发布的只读副本取一个引用。查询结果只在仍属当前实例时写回：查询期间 core 换了代，这份数据既不写回也不覆盖新实例的缓存。

**依赖**：`mesh-engine`（快照类型与日志句柄）、`mesh-etrpc`（自己发起仪表盘查询与协议结构）。

**要点**：

- JSON 的形状是前端契约的一部分，逐字段对照 `frontend/src/api/types.ts`。`publicIps` 必须是 `[]` 不是 `null`；`nodes` 是 `[]`（core 未运行）或 `null`（core 在跑但查询失败）或行数组，三态都要出现在类型里。`count` 为 1 时必须省略。
- `/api/quit` 要真的结束客户端，所以退出动作在构造面板时一并注入；面板关闭是幂等的，只关监听。

### 3.8 `mesh-client`（bin）

**职责**：进程形态。参数解析（含 `--root` 与 `--data-root`）、单实例锁、线程装配、退出顺序、桌面/headless 分支、托盘、浏览器与资源管理器、消息框、启动成功时提交 `bin/current`、headless 的日志跟随与控制台附着。命令行的地址与设备名覆盖项连同形态一起交给引擎，由引擎在启动时合并，主程序不直接读业务配置。

**模块**：`main`（形态判定、装配、退出收尾）、`cli`（手写解析，风格同启动器 `args`）、`instance`（锁与「唤起已有实例」）、`commit`（启动成功后提交 `bin/current`）、`headless`、`follow_log`、`platform`（Windows/Unix 的窗口、浏览器、消息框、主机名）、`tray`（Win32，仅 Windows）。

**拥有的状态**：退出入口（幂等，按注册顺序：先停 core、再注销自启、再停面板监听、最后退出进程）、托盘模型（版本、地址、更新行几项）、启动参数。

**依赖**：`mesh-install`、`mesh-engine`、`mesh-panel`、`mesh-text`；Windows 加 `windows-sys`，Unix 加 `signal-hook`。

### 3.9 `mesh-launcher`（bin `mesh`）

**职责**：安装根的写者。两条命令：不带安装参数是普通启动（拉起 `bin/current` 选中的槽，随即放手，不观察结果），带 `--file` / `--url` 是安装（装进候选槽，拉起并等它提交 `bin/current`）。

Linux 上还消费数据根里的 `update.tar.zst` 与它的 `.sha256`：先比对摘要，再解包。改动安装根的动作全部在持有真实 `install.lock`（在安装根）写锁的事务之内：解包到 `bin/.staging`、按清单核对文件集合、清空候选槽并 rename 提升、拉起，确认成功之后删旧槽（选槽时不删任何槽）。

普通启动不需要安装写权：安装根可写时用写事务（顺带修复 `current`），不可写时用只读句柄独占同一把锁，锁文件不存在或读不出来时退化为无锁只读启动。

启动器从不提交 `bin/current`，只在它缺失、非法或指向无效槽时补写一次。

**模块**：`main`（参数、根目录、日志、分派）、`args`（两条命令的形状与互斥）、`install`（只读选槽 `State` 与写事务 `Tx`：修复 `current`、装包、消费待装包、两条出口、确认、失败收尾、预算与校验；`advance` 是两个入口共用的推进规则）、`launch`（客户端子进程句柄：拉起、问死活、停并确认退出）、`supervisor`（Linux 常驻监督，把退出码透传给 systemd）、`log`（`<安装根>/log/launcher.log`，同时写 stderr）。

**一次安装的产物与判据**：

| 产物 | 是什么 | 判据作用 |
| --- | --- | --- |
| `bin/current` | 一行槽名 | **唯一持久安装状态**；文件不在 == 还没提交过 |
| `bin/<槽>/version.json` | 该槽的版本清单 | 槽是否有效只看它：验签、槽位、平台、文件集合 |
| `bin/<槽>/` | 一个槽 | 当前槽或候选槽；候选槽没有有效清单就是半包 |
| `update.tar.zst` | 客户端交接的「请安装」信号（`.part` 是下载中） | 不是判据：只由消耗它的安装事务删掉 |

一次安装按下列顺序推进：

1. 包字节闸：超过上限的包在求摘要、读清单之前就拒绝。
2. 不变量：`current` 不得已等于本次候选槽。
3. 候选槽 = 非当前槽；清理上一次中断留下的 `bin/.staging`，新建暂存目录。
4. 解包到 `bin/.staging`：条目名、条目类型、条目数、清单字节、解压后字节与时限在同一遍里判，同时读出包根 `version.json`。
5. 验签并确认清单是客户端槽位、本机平台的；不比当前槽新、或该版本失败次数已满即拒绝（`--force` 跳过这两条）。
6. 按最终落盘的内容核对暂存目录的 `version.json` 与文件集合；再确认 `current` 仍不是候选槽。不过即删暂存目录，不计次。
7. 清空候选槽，把暂存目录 rename 提升为候选槽。
8. 拉起候选槽的 `mesh-client`，等 `bin/current` 变成该槽名（60 秒）；没变或子进程退出即失败。
9. 成功：客户端已提交 `current`，清该版本的失败计数，删掉旧槽。
10. 失败：先停并确认退出，停得掉才按版本记一次失败；`current` 不动、候选槽保留。

**两条出口**：普通启动拉起选中的槽，**不等确认**——`current` 本来就指着它（缺失或无效时由写事务修复；安装根不可写时跳过修复，启动成功后由客户端提交），确认恒为真。安装拉起刚装进候选槽的那一份并等 `current` 变成它。四个入口（安装之后、普通启动、确认被打断后的下一次启动、Linux 常驻监督）共用同一套事务规则：只读选槽（`State`）→ 写事务修复 `current`（普通启动不可写时跳过）→ 有包则 `advance(Pending)` / 显式包 `advance(Package)`；出口按这一轮有没有装包分成这两类。

| 结局 | 处理 |
| --- | --- |
| 包不可用（大小、清单、签名、平台、更新方向、失败次数） | 拒绝安装；候选槽未动，暂存目录已删 |
| 解包或落盘后校验不过 | 删掉暂存目录；候选槽未动，不计次 |
| 进程创建失败 | 记一次失败；`current` 不动，候选槽保留 |
| 确认超时或进程提前退出 | 先停并确认退出，再记一次失败；`current` 不动，候选槽保留 |
| 停不下来 | 不动 `current`，保留候选槽，不计数，下一轮接着判 |
| 确认成功 | 清失败计数；删掉旧槽 |

**谁消费 `update.tar.zst`**：Linux 上只有常驻启动器每轮循环里的待装包步骤——先过包字节闸、对摘要，再解包并读包里的清单；不比当前槽新、清单读不出、摘要不符都当场删掉，装与不装都删包与摘要。Windows 上没有人按固定名去读：客户端在持锁时把 `.part` 改名成这个路径，再把它作为 `--file` 交给启动器；启动器只在路径正好是数据根里那一份时删它（成功失败都删），指向别处的 `--file` 是用户文件，原样保留。

**拥有的状态**：安装根路径、验签公钥与写事务持有的 `install.lock` 写锁（当前槽每次从 `bin/current` 现读，不留内存副本）；客户端子进程句柄（Windows 是自己 `spawn` 的 `Child` 或 `runas` 交回的 `HANDLE`，Unix 是 `Child`）。除此之外没有跨调用的内存状态。

**依赖**：`mesh-install`（布局、清单、签名、失败计数、锁、版本比较）、`mesh-text`、`zstd`、`tar`、`sha2`；Windows 另加 `ureq`（`--url` 下载）与 `windows-sys`（runas、`TerminateProcess`、`WaitForSingleObject`）；Unix 的 `--url` 调系统 `curl`。

**注**：

1. Windows 拉起客户端要过 UAC：`CreateProcess` 返回 `ERROR_ELEVATION_REQUIRED(740)` 时改用 `ShellExecuteExW` 的 `runas`，并必须保留 `hProcess`——没有句柄就无从确认新版退没退，确认超时后不能安全换槽目录。
2. Windows 上安装失败后要自己把当前槽拉回来：启动器装完就退，没有别人替它拉起。Linux 的常驻启动器回到循环开头重走一遍。
3. 槽目录与清单必须是同一个集合（`version.json` 除外），清单必须列出主程序与内核；选槽与装包后的校验共用这一个判据。
4. 预算收在一处：1024 条目、64 KiB 清单、256 MiB 解压后、120 s（读清单与解包共用同一个截止时刻与同一遍扫描）、解压窗口 `window_log_max = 26`；包字节上限 200 MiB 对两条入口都生效，`--url` 下载另加 300 s 时限。发布端在收包时用同一组上限，只有解压窗口更紧（32 MiB，见 [updates.md](../docs/contract/updates.md)「启动器侧的预算」）。条目、清单、声明字节与写出字节在同一遍解包里判完，写的是 `bin/.staging`，候选槽尚未动；触发上限即删暂存目录。
5. 每次启动先把自身版本与文件摘要写进 `launcher.json`（编进二进制的版本；不是合法版本号的开发构建不写，客户端按「没有记录」放行一次；摘要与盘上文件对不上时那条版本号同样不被采信）。`Launch` 在 Linux 上把客户端的退出码透传给 systemd。

## 4. 并发模型

### 4.1 线程一览

| 线程 | 数量 | 阻塞在 | 发消息给 |
|---|---|---|---|
| 主线程（Windows 桌面） | 1 | `GetMessageW` 消息泵 | 托盘动作线程（channel） |
| 引擎 | 1 | 命令队列 | 面板回复（一次性）、只读视图、提示通知 |
| core 托管 | 1 | `recv_timeout(100ms)` | 引擎（事件） |
| core 输出泵 | 2 | 管道读取 | 日志（直接写，见 4.4） |
| 心跳 | 1 | ticker + HTTP（≤20s） | 引擎（心跳结果）；请求参数先从只读视图读 |
| STUN 刷新 | 1 | ticker 20s + TCP（≤3s） | 引擎（STUN 结果） |
| 下载 | 按需 | HTTP（≤5 分钟） | 引擎（下载结果） |
| 面板 HTTP | 4（线程池） | accept / 请求 | 引擎（命令 + 回复） |
| 托盘动作 | 1 | channel | 引擎（命令 + 回复），失败时弹框 |
| 信号（Linux） | 1 | `signal_hook` 迭代器 | 退出入口 |

没有异步运行时，没有 `select!`：**每个 actor 一个入队点**，多路等待就变成「一个 channel + 消息枚举」。

Linux headless 上主线程不跑消息泵，只等退出（SIGTERM 或 `/api/quit`）；引擎、core、面板线程与桌面形态相同，所以两个平台的线程模型只有主线程一处不同。

### 4.2 谁持有 core 子进程句柄

只有 core 托管线程。`Child`、pid、Job 句柄都不离开它；其他线程只能通过命令通道提要求、通过事件收结果。理由：

- Job 对象与 `Child` 的所有权本来不可共享；在多个线程之间共享子进程句柄，就得多一层容易出错的锁。
- 停止需要「先礼后兵」（软停 → 5s → 强杀）并等待退出，只有一个线程做这件事时不需要额外的互斥。

core 线程的主循环用 `recv_timeout(100ms)`：既能处理命令，又能每 100ms 回收子进程。代价是退出检测延迟 ≤100ms，相对 30s 的重拉间隔可以忽略。

### 4.3 串行化点

1. **core 启停**：core 线程的命令队列。配置同步与崩溃重拉都往这里排队，不会出现「两个 core 抢同一个虚拟 IP」。
2. **配置应用**：引擎线程一次只处理一条消息，所以「停 core → 写 TOML → 起 core」不会被另一条配置消息插进来。
3. **心跳节奏**：心跳线程一轮结束才等下一 tick，两轮不会并行。
4. **凭据上报**：`credential_id` 现取磁盘事实与 core 已确认的规格（`Identity::credential_state`），不缓存；只有引擎线程调它，心跳线程读的是发布出去的副本。
5. **更新**：更新阶段（空闲 / 下载中 / 已就绪 / 会再试 / 停手）由引擎独占；下载线程只回报结果。
6. **跨进程**：两个文件锁，见 4.7。线程之间没有别的锁。

### 4.4 共享内存只剩两处

- 引擎发布的只读视图（`RwLock<Arc<Published>>`）：引擎每处理完一条消息换一次 `Arc`，面板与托盘同步线程只读。**这是唯一的跨线程共享可变状态。** 面板一次请求只 clone 一个 `Arc`，不复制快照；`config_hash` 在引擎发布时现读现算，心跳线程读它组请求。
- 日志（`Mutex<Inner>`）：core 输出泵与引擎都通过同一个 Logger 句柄写，同一把锁保护「按行追加 + 裁剪 + 内存环形队列（最近 `200` 行）」。面板从队列尾部取最近几百行，不读日志文件。

引擎阻塞在 core 命令回复上（最长 25s）时，面板读的仍是上一份快照，不会挂——这是把快照从引擎里搬出去的唯一原因。

### 4.5 托盘：UI 线程与后端

```
  主线程（Win32 消息泵）                     引擎线程
   隐藏窗口 + Shell_NotifyIconW               只读视图写入
   WM_COMMAND  →  菜单 id                       ↑
        │                                       │
        └──► mpsc<MenuId> ──► 托盘动作线程 ──► 命令(带一次性回复)
                                  │            │
                                  └── 失败时 MessageBoxW

   收到 WM_APP_SYNC ──► 按托盘模型刷菜单 ◄── Arc<Mutex<TrayModel>> + PostMessageW
```

- **托盘 → 后端**：`mpsc::Sender<MenuId>` 给「托盘动作线程」（普通线程，不在消息泵里）。它可以同步等引擎的回复并在失败时弹框。菜单本身不等待任何结果。
- **后端 → 托盘**：`Arc<Mutex<TrayModel>>` 存「想让菜单长什么样」，再用 `PostMessageW(WM_APP_SYNC)` 叫醒消息泵去刷。发送方永不阻塞；同一状态反复投递只是多刷一次。
- **为什么不能反过来**：菜单文字必须在创建它的线程上改，而那个线程必须长期阻塞在 `GetMessageW` 里；引擎不能跑在它上面。
- **更新行**：托盘模型里的更新项是「没有 / 下载中 / 可安装（版本号）」，对应菜单里的隐藏、禁用、可点三态。
- **自启没有开关**：启动时注册、用户退出时注销，两个动作都幂等且失败只记日志；注册失败的原因进快照的 `autostartError`，设置页显示「未生效」，免得用户等到下次开机才发现没起来。

### 4.6 退出只有一条路

一个幂等入口，收尾步骤由拥有资源的线程按注册顺序执行：先停 core（core 线程停并回确认，`mesh-engine` 在 `spawn` 时注册），再停面板监听（`mesh-client` 在面板起来后注册），最后退出进程（日志文件随进程关闭）。托盘退出、`/api/quit`、SIGTERM、更新交接都调它；更新交接必须先拉起启动器再退出。

### 4.7 进程之间：两个锁

两个锁回答不同的问题，互不替代：

| 锁 | 回答的问题 | 谁持有 | 持有多久 |
|---|---|---|---|
| `instance.lock` | 这份数据根是不是已经有一个客户端 | 客户端（取得后持有到进程结束） | 整个进程；启动器只试拿一次就放开 |
| `install.lock` | 安装根现在是不是有人在改 | 启动器（写事务）；普通启动在安装根不可写时以只读句柄独占同一把锁；客户端的两次写：提交更新包、替换启动器 | 安装事务从入口到等完启动确认；普通启动持到拉起；客户端的写只覆盖该动作。Windows 一条命令一个，Linux 有待装包时每轮一个写事务 |

- `instance.lock` 只回答「有没有客户端在跑」。启动器拿它不是要占住，而是试一次：拿得到就是没人跑，立刻放开。崩溃由内核释放，不会留下要人工删的锁文件。
- `install.lock` 非阻塞地取；写路径拿不到就报「安装根正被占用」，不排队。
- Linux 常驻启动器只在写安装根时取写事务（取写锁 → 选槽 → 消费待装包 → 拉起 → 确认）；没有待装包时按普通启动处理：安装根可写用写事务，不可写用只读句柄独占同一把锁，锁文件不可读时无锁只读启动。等客户端运行期间不持锁——客户端提交更新包与替换启动器要用同一把锁，一直握着就永远提交不了。客户端拿不到只影响这一次提交：包留在 `.part`，下一轮心跳再试。
- 冲突不靠锁预防，而是入口前提：
  1. **Linux 上手工安装先停服务。** 客户端在跑时它占着 `instance.lock`，手工 `mesh --file` 会被判据拒绝；`systemctl stop` 之后才能装。
  2. **Windows 上客户端在跑时，`--file` 必须带 `--wait-for <pid>`。** 启动器等它退出（上限 60 s）；没有这一项就直接拒绝，不在运行中的客户端脚下换 `bin/`。

## 5. 错误分层

| 层 | 错误类型 | 内容 |
|---|---|---|
| `mesh-install` | `Error { ManifestRead, Io, AlreadyRunning }` | 清单读不出来（版本号非法也归在这里）、普通 IO、锁被占。`AlreadyRunning` 必须独立成变体：上层要据此走「唤起已有实例」或「下一轮再提交」而不是报错 |
| `mesh-state` | `Error { Io, Parse, KeyLength, Harden, EmptyRoot }` | 文件读写与格式；`Harden` 是 `config/` 收紧失败，打开即失败，不留「能用但不可信」的状态；`client.key` 长度异常直接失败，不重建 |
| `mesh-remote` | `Error { Unauthorized{code, server_time}, Api{status, code, message}, Transport, Decode, Sealed }` | `Unauthorized` 带 `code` 与 `Date` 偏差，因为引擎要分两支：时钟偏差 / 其它；`Sealed` 是凭据解封失败，引擎据此不写盘 |
| `mesh-etrpc` | `Error { Connect, Frame, Protocol{field}, Rpc(String), Timeout }` | `Rpc(String)` 已在 crate 内把 core 的错误 oneof 翻成一句话 |
| `mesh-core` | 不出现在 API 上 | 失败一律折成「启动失败」与「已退出」两个事件：「core 起不来」对引擎是一个状态，不是一个要向上传播的错误 |
| `mesh-engine` | 后台路径不返回 `Result` | 失败写进 `status`/`last_error`；只有「用户动作」返回 `Result<Snapshot, String>` |
| `mesh-panel` | 不定义错误类型 | 直接把 `String` 写进 `{"error": ...}` |
| `mesh-client` / `mesh-launcher` | `Result<(), String>` | 启动路径（锁、清单、面板监听）失败就报一句人能看懂的话，Windows 上再弹框。两个二进制的约定一致 |

**传播规则**：

1. 只在需要分支的地方匹配具体变体（401 的 `code`、`AlreadyRunning`、凭据三态），其余在边界处 `map_err` 成一句话。
2. **禁止在库 crate 里用 `anyhow`**：它把「哪层出错」抹成字符串，而 401 分支正需要那个类型。
3. 不建公共错误基类、不跨层包 `Box<dyn Error>`：各层用 `thiserror` 定义自己的枚举，`Display` 就是给面板与日志看的那句话。
4. 「预期内的可恢复失败」不算错误：core 反复起不来、心跳超时、配置同步失败都属于状态机要表达的状态，不是要冒泡的 `Err`。

## 6. 为什么这么切

**切分依据只有两条**：（a）这个模块是否被**两个以上**的消费者使用（`text`、`install`、`state`、`remote`、`etrpc`、`core`）；（b）这个模块是否有**独立的并发/线程故事**（`core` 独占子进程、`panel` 独占监听、`client` 独占托盘）。其余一律是 crate 内模块——Rust 的模块边界是免费的，Cargo 成员边界不是。

所以 `engine` 是一个大 crate 而不是几个：心跳、配置同步、core 启停共享同一份可变状态（控制面、身份、core 恢复、更新），拆开只能共享锁或再加一层消息转发。日志与自启也是 crate 内模块，因为只有引擎与面板用，而面板经引擎拿日志。

### 放弃的替代切法

| 备选 | 为什么不 |
|---|---|
| 单个 crate + 模块（不分 workspace） | 没有编译期的方向约束，引擎会慢慢把面板、托盘都拖进来；启动器也没法复用 `install`。没有共享 crate 时，版本比较与失败计数只能每个二进制各写一份 |
| 按层切（domain / app / infra） | 每个概念只有一个实现，没有第二个实现也没有替换需求，纯增抽象层 |
| 引擎拆成心跳、配置、core 同步三个 crate | 三者共享同一份可变状态，拆开后只能靠共享锁或消息转发，比同 crate 内模块更差，且「谁拥有状态」变得说不清 |
| 面板独立进程 | 多一份生命周期、端口协商与失败模式；收益只有「面板崩了不影响网络」，而面板只是回环 HTTP 的十个 handler |
| 按平台切 crate（`mesh-win` / `mesh-linux`） | 90% 代码共享，`cfg` 会在 crate 边界上来回转发；改用 crate 内 `#[cfg]` 模块，`cfg` 只出现在文件名/平台标识、托盘、Job 与停止、自启、退出握手五处 |
| 合并启动器与客户端成一个二进制 | 清单不同（一个要求提权、一个不要求），完整性级别不同；Linux 上启动器必须在 `bin/` 损坏时还能跑；Windows 上启动器要在客户端退出之后继续工作 |
| 用现成托盘库 | 它们要的是「框架的事件循环」，会和「后端跑在线程里、主线程只跑消息泵」的模型互相让位；手写只多几百行但顺序完全可控 |
