# 客户端审查回应

- 审查记录：[REVIEW.md](REVIEW.md)（基线 `c27d11a`，2026-11-29T21:42:10+08:00）
- 回应时间：2026-11-29T22:12+08:00
- 未发版；只改源码与文档。

## 逐条回应

### [P0][F1] 控制面连接未强制 TLS —— 未修

控制面地址是配置项，客户端默认值指向反代上的 `https://` 域名；「非回环必须 https」这条规则本身可以做，但要做对得先回答「证书校验失败时是拒绝启动还是降级为离线」——现在没有证书配置项，也没有备选信任源，强制之后自签部署会直接不可用。

记入 `PENDING.md`：设置入口与远端层统一解析 URL，非回环要求 `https`，重定向不得降级。

### [P0][F2] 高权限路径的权限检查下沉 —— 未修（文档已按实现写清）

代码未动。`crates/state` 的判据是「验证、不收紧」，启动器不参与。把检查下沉到 `mesh-install`、覆盖槽内全部运行依赖、并在安装时建立路径信任，是一个独立的模块改动，会同时影响 Windows 与 Linux 的启动前闸门。

`client/DESIGN.md` 第 5 节原来是「Administrators 与 SYSTEM 完全控制，其它本地账户只读执行」这类只描述安装包形状的话；现在按代码写清了两档判据（Windows 的安装根/祖先两套访问位与四元白名单，Linux 的属主、共享写位、可执行位），以及「放行当前用户」的理由。

### [P0][F3] 本地面板不识别 OS 管理身份 —— 接受为部署前提

面板没有、也不打算有「调用方是哪个 OS 用户」的判断：它监听回环，同机任何进程都能连；Host + 同源挡的是借浏览器驱动副作用接口的跨站请求，不是身份。授权主体就是**本机同一用户**——该用户的任何进程本来就能做面板能做的事，接口没有扩大权限。

这一前提写进了 `client/DESIGN.md` 第 7 节，同时写明多用户主机上要换成带 OS 访问控制的本地 IPC。代码不改。

### [P0][F4] 签名私钥进入通用 CI —— 部分修复

- `README.md` 的「发布包由离线私钥签名」改为与流水线一致的说法；`DESIGN.md` 的发布签名一节同步。
- `--clobber` 覆盖同版本资产未改：`client/.github/workflows/release.yml` 的补包策略是「对已发版本重跑会覆盖」，改它要先定「补包用新版本号」在自动化里的执行方式（发布 job 目前允许手动 dispatch 填版本）。记入 `PENDING.md`。

### [P0][F5] Linux 隐式更新容许缺少整包授权记录 —— 已修

`install.rs` 的 `apply_pending`：摘要记录不存在时不再「只验包内清单就装」，改为按 `launcher.error.pending_digest` 拒绝，包与摘要一起删。手动安装（`--file`/`--url`）不经过这一支，仍是操作者的显式选择。

验证：新增 `a_pending_package_without_a_digest_is_discarded`（`#[cfg(unix)]`）——候选槽不动、`bin/current` 不动、待装包被删。

### [P1][F6] 数据根未沿进程链传递、安装互斥身份绑定错误 —— 已修

| 位置 | 改动 |
| --- | --- |
| `launcher/src/launch.rs` | `start(exe, root, data)`，两个平台（含 Windows 的 runas 分支）都给客户端带上 `--data-root` |
| `engine/src/update.rs` | `handoff_command` 增加数据根参数，交接启动器时一并传 |
| `launcher/src/install.rs`、`engine/src/update.rs` | 安装事务的锁由数据根改为安装根（`Lock::owner_path(root)`），两个数据根指向同一个安装根时仍是同一个写者；实例锁仍按数据根 |

验证：`the_handoff_carries_the_package_digest` 增加 `--data-root` 断言；`cargo check --workspace --all-targets` 无告警。

未覆盖：自启动任务（`Mesh Client`）的命令行没有数据根——自定义数据根 + 开机自启的组合仍是错的，记入 `PENDING.md`。

### [P1][F7] 等待指定进程之后未复核实例状态 —— 已修

`install::run` 把「有 `--wait-for` 就信它」改成：等完之后统一用实例锁确认一次静止状态，还在跑就按 `INSTALL_ERROR_ALREADY_RUNNING` 拒绝。等待结果只当作生命周期信息。

### [P2][F8] 凭据有效期没有进入期望规格 —— 未修

`state` 里存着 `expires_at`，面板也已经显示。要不要「过期即停 core」不是客户端能单独决定的：EasyTier 对数据面凭据的实际判定未知，控制面不可达时停 core 会让节点因为本地时钟或离线而失去本可用的网络。这一条需要与控制面一起定「签发、轮换、确认、失效」的规则，记入 `PENDING.md`。

### [P2][F9] 待装包摘要读取没有资源预算 —— 已修

`pending_digest` 先 `metadata` 判长度（上限 128 字节），读回后校验 64 位十六进制，不合格按缺摘要处理。整包摘要与包大小仍走 `check_package_bytes` 与 `Budget`。

### [P2][F10] 显式包路径的旧布局回退 —— 已修

删掉 `resolve_package` 与它的迁移测试：`--file` 给什么就装什么，找不到由调用方报错。`launcher.error.migrate`、`launcher.text.migrated` 两条死文案一并删除。

### [P3][F11] 权限校验职责泄漏到延迟错误 —— 未修

`Store::open` 把 `harden_dir` 的失败留在 `harden_error` 里、仍然返回可用的 Store，引擎在 `startup` 里读它并硬失败。改成「打开失败」会让测试里大量临时目录（属主正确但不一定能改 DACL/ACL）直接失败，也要把「不可安全使用」做成类型状态。

生产路径已经会拒绝启动，区别只在错误出现的层次。记入 `PENDING.md`：安装信任校验与数据目录初始化拆成两步，`open` 失败即返回错误，测试改用受控目录。

### [P3][F12] 文案与文档 —— 已修

| 位置 | 改动 |
| --- | --- |
| `core.error.core_not_found` | 「找不到 {0}，请在设置页填写 core 路径」→「未找到 EasyTier 核心程序 {0}，请修复安装」（设置页没有 core 路径这一栏） |
| `engine.text.key_rejected` | 改为「设备公钥未获控制面授权（{0}）。请在控制台注册设备或重新绑定公钥。」 |
| `launcher.error.install_and_reload`、`launcher.text.reloaded` | 「拉起」→「启动」 |
| `launcher.error.candidate_not_stopped` | 改为「无法确认候选槽 {0} 的客户端已退出：{1}」 |
| `launcher.error.no_slot` | 改为「没有可启动的安装槽。请执行 `mesh --file <安装包>` 安装客户端。」 |
| `engine.text.no_credential`、`engine.text.not_configured` | 「尚未拿到凭据」→「尚未获取凭据」；「尚未配置：还没有控制面地址」→「未配置控制面地址」 |
| `engine.log.harden_failed` | 未改：日志只有类别、没有等级字段，等级就是正文里的 `ERROR ` 前缀；去掉它等于把这条降级成普通信息 |
| `README.md`、`MODULES.md` | 「零依赖地板」→「不依赖 workspace 内部 crate 的基础模块」；「筐」→「用途不明确的通用模块」；`bin/version.json`→`bin/<槽>/version.json` |
| `MODULES.md` 的 `mesh-etrpc` | 删掉「与 `client-prototype/.../wire.go` 逐条对应」，改为「字段号以现行 EasyTier RPC 定义为准，由测试向量固定」 |
| `crates/panel/src/guard.rs` | 删掉「判据逐条照 Go 的 `internal/uits/server.go`」 |
| `DESIGN.md` | 第 5 节重写为两平台的实际判据；第 59 行清单路径修正；新增第 7 节说明面板的授权主体 |

跨端的根文档（`../README.md`、`../DESIGN.md`、`../docs/security.md`、`../docs/contract/*.md`）不在本仓库、没有版本回退，未改动，按审查条目逐条列出待确认。

## 构建与测试

- `cargo fmt --all --check`：通过。
- `cargo check --workspace --all-targets`：通过，无告警。
- `cargo test -p mesh-engine -p mesh-launcher -p mesh-install -p mesh-state -p mesh-text --offline`：全部通过——引擎 127 项、启动器 52 项、安装 44 项、状态 19 项、文案 14 项，共 256 项。
- 未运行：真实 UAC、Windows 服务生命周期、Linux 常驻启动器、双进程安装事务、真实 EasyTier 网络。

## 补记（2026-11-30）

本条回应之后，客户端仓库又落了 `ca12f73..88b2c12`。下表是被标为「未修」或「部分修复」的条目现在的状态。

| 条目 | 现状 |
| --- | --- |
| [P0][F1] | 部分修复（`4cb46a2`）。设置入口与远端层统一规范化基地址：不写协议时按主机补（私网与回环补 `http`，其余补 `https`），明文 `http` 只对私网与回环放行，其余在保存设置与 `Client::new` 两处被拒（判据是 [crates/remote/src/lib.rs:108](../../crates/remote/src/lib.rs#L108) 的 `check_plaintext`）。重定向降级仍未处理：`ureq` 默认跟随最多 5 跳，`check_plaintext` 只看基地址，控制面回一个指向公网 `http://` 的 302 时后续请求以明文发出。记入 `PENDING.md`。 |
| [P0][F2] | 已修（`91bd046`）。判据下沉到 `mesh-install`：Windows 是安装根与祖先两套访问位加四元 DACL 白名单（当前用户不在白名单内），Linux 是属主、共享写位、祖先（含粘滞位与符号链接）与可执行位。启动器在 exec 前 `verify_install_tree`，客户端启动闸门先 `ensure_install_tree`（收紧后校验），启动器与引擎共用同一个判据。`client/DESIGN.md` 第 5 节与一张时序图（`2606aa5`）同步。 |
| [P0][F3] | 前提未变，令牌把「能连回环的任何进程」收窄成「能读到这个令牌的进程」：32 字节随机、进程启动时生成，`/api/*` 校验 `Authorization: Bearer`（常量时间比较），前端存 `sessionStorage` 并把地址栏里的 `?token=` 抹掉。带令牌的地址另存 `config/ui.json`（Unix `0600`）供再次唤出，所以令牌不是「只驻内存」；同机同一用户的进程仍能拿到它，授权主体因此仍是「本机同一用户」。同源与 Host 判据保留。 |
| [P0][F4] | `--clobber` 保留：Windows 构建用 `/Brepro` 做到同 commit 可复现，补包改用新版本号。workflow 里第三方 action 与签名工具仍是可变引用，留在 `PENDING.md`。 |
| [P2][F8] | 未修，仍在 `PENDING.md`。 |
| [P3][F11] | 已修。`Store::open` 收紧 `config/` 失败即返回 `Error::Harden`，`harden_error` 字段与方法一并删除；引擎改为先建日志、再开 Store，失败交给 `startup::config_blocked` 写同一种 ERROR 并终止启动。安装树校验与数据目录初始化因此是两个独立步骤，`startup::check` 不再接收那个可选原因。 |

跨端根文档已按上述两处实现同步：`docs/security.md` 与 `../DESIGN.md` 的明文例外、`docs/contract/device-api.md` 与 `docs/contract/server.md` 的凭据清理与 `state` 列。

验证：`cargo test -p mesh-install -p mesh-state -p mesh-launcher -p mesh-engine --offline` 通过——引擎 127、启动器 52、安装 46、状态 18，共 243 项。

另：Windows「打开面板」由 `explorer.exe` 改为 `rundll32.exe url.dll,FileProtocolHandler`（`88b2c12`），不属于本轮条目。
