# Rust 客户端审查回应

## 基线与范围

- 回应时间 `2026-12-04T16:00+08:00`，对应[审查](./REVIEW.md)（基线 `184d779`，分支 `main`）。
- 修复在 `main` 上完成，审查记录、回应与本轮改动合并为一次提交（提交信息引用本目录名）。
- 本轮同时按工作区要求做了死代码清理与 `.tmp`/构建缓存目录整理，见文末。
- 未改动 `server/`、`client-prototype/`；未触碰已归档的旧审查记录。

## 结论总览

| 项 | 结论 | 摘要 |
| --- | --- | --- |
| F1 启动器提交顺序 | 采纳 | 持锁在目标侧暂存、校验暂存对象（类型/可执行位/摘要）后再原子改名；失败保留旧文件与旧事实 |
| F2 安装树校验失败仍启动 | 采纳 | 执行前改为 `ensure_install_tree`（写事务路径）与 `verify_install_tree`（只读普通启动），失败即拒绝 |
| F3 探测授权与目标边界 | 部分采纳 | 接收侧按契约做清单范围校验并逐条记录丢弃原因；认证传输与部署授权策略未做 |
| F4 清单/探测未随身份失效 | 采纳 | 身份代次绑定清单、结果与在途轮次；重置/换绑/失效即作废并停排期 |
| F5 恢复入口丢失未停止结果 | 采纳 | 事务出口保留 `NotStopped` 分类，按进程事实决定是否恢复 |
| F6 探测轮次无全局预算 | 采纳 | 单一调度所有者、轮次 id、跨轮共享并发预算、单目标含解析时限、整轮预算、空清单不排期 |
| F7 HTTP/UDP 判定 | 采纳（含一处按契约的偏差） | 仅 2xx 在线；非 2xx 归 `unexpected` 并保留状态码；最终 3xx 离线；UDP 校验对端与地址族 |
| F8 `Published.beat` 与视图重建 | 部分采纳 | 删除无消费者的心跳输入；服务视图只在清单/结果变化时重建；未改成 `Arc` 共享 |
| F9 EasyTier 常量表 | 采纳 | 删除 `WIRE_VERSION`、`URL_FIELD_URL` 与模块级 `allow(dead_code)` |
| F10 日志队列容量 | 采纳 | 容量收敛到读取窗口 200 行，保留先筛选后截断 |

## 逐项回应

### [P0][F1] 启动器最终工件校验晚于覆盖旧可执行文件

采纳。`update.rs` 删除 `replace_across_volumes`/`EXDEV`，改为 `stage_launcher`：持 `install.lock` 复制到目标侧固定暂存名（`mesh.exe.new`，与目标同卷），对**这个对象**校验普通文件、Unix 可执行位与 SHA-256，全部通过才 `rename` 覆盖；成功后才更新 `installed_version`/`installed_sum`，失败只动暂存名。失败分两类：IO 类保留暂存件与声明、下一拍重试；内容类标记 `Artifact::Failed{Content}` 不再自动重试。下载阶段早期校验保留。

验证：`a_launcher_commit_stages_verifies_and_promotes`、`a_launcher_staging_failure_keeps_the_old_launcher`、`a_rejected_launcher_staging_object_does_not_replace_the_launcher`、`a_staged_launcher_changed_before_commit_is_refused`（后者补旧文件与旧事实断言）。

### [P0][F2] 安装权限校验失败仍允许启动客户端

采纳。`start()` 改为 `ensure_install_tree`（先收紧再校验），并新增 `start_read_only()` 给拿不到安装根写权的普通只读启动（只校验），两条路径失败都返回 `launcher.error.slot_untrusted` 并拒绝启动；普通启动、候选试启动与回滚统一走这一条。删除不再成立的文案 `launcher.text.install_untrusted`（中英各一行）。

验证：新增 `an_untrusted_install_tree_refuses_to_launch`、`a_trusted_install_tree_launches_the_client`、`a_read_only_launch_still_requires_a_trusted_install_tree`、`a_candidate_with_an_untrusted_install_tree_is_not_started`，并把断言旧语义的用例改为新语义。

未验收：Windows UAC 提权启动与真实 Program Files DACL、Linux root/systemd 受保护安装路径；本机非管理员，5 条需要真实安装根的拉起用例在 Windows 上跳过（代码在 Linux/管理员环境会执行）。

### [P0][F3] 服务探测没有独立建立控制面授权及目标访问边界

部分采纳。新增 `crates/engine/src/services/manifest.rs`：在接收侧按 `docs/contract/server.md`「服务清单」校验分组数（≤100）、条目总数（≤100）、规范序列化字节（≤64 KiB）、类别长度与唯一性、`id` 字符集/长度/唯一性、`name` 长度、协议与 `action` 取值、`address` 形状（`host:port` 或 http/https URL 与长度），以及「hash 为空却带分组」这类不一致；整份不合约整份丢弃（旧清单保留），单条不合约只丢该条，原因逐条写日志，供「为什么面板上没有这条服务」追溯。

未采纳：要求清单通过已认证控制面传输或独立可验证授权、按部署政策限定目标网段与跳转授权。这需要先定部署政策并同步契约与服务端，且服务端本轮挂起，不在本次改动范围内；`docs/security.md` 的信任根表因此未改。

### [P1][F4] 服务清单和在途探测未随身份重置或换绑失效

采纳。`Control` 新增身份代次（`unbound` 与显式 `identity_changed` 递进；`rebind` 只推进请求代次，手工重连不换身份），`services::State` 绑定该代次；换绑、重置、身份失效即清空清单、结果与在途轮次并停止排期，当前身份无清单时上报空摘要。`Cmd::Probed` 携带身份代次、轮次 id 与清单 hash，三者都对得上才更新视图。

验证：`control::tests`（重置换代、重连不换代、显式换代）、`services` 的换身份丢弃旧结果、引擎级 `an_identity_change_drops_the_service_list_and_late_probe_results`。

### [P2][F5] Windows 恢复入口丢失候选进程尚未确认停止的结果

采纳。`run_locked` 返回 `RunFailure{Recoverable, NotStopped}`，`from_boot` 按 `BootFailure` 的进程事实分类；`run()` 出口经 `settle`：只有 `Recoverable` 才 `recover`，`NotStopped` 直接返回明确错误，不用实例锁观测代替停止确认。

验证：`a_candidate_failure_is_classified_by_the_process_fact`、`a_candidate_that_may_still_run_is_not_recovered`，并更新受新语义影响的两条恢复用例。

### [P2][F6] 探测轮次的并发与超时没有形成全局预算

采纳。调度状态集中在 `services::State`：轮次 id 只增、旧结果按 id 丢弃；在途时清单再变只登记最新待生效轮次并取消旧轮次；空清单保留视图与摘要但不排期、不起线程；`PROBE_ROUND_BUDGET`（60 s）在轮到点时先判作废再重排；并发预算改为进程内共享（跨轮次 ≤8），单目标 `2 s` 时限包含解析后剩余时间再建连/收发。

验证：`services` 新增 8 条（新清单清结果并排一轮、非法清单整份丢弃、身份换代丢弃、空清单停排期、在途只留最新待生效、整轮超时重排、HTTP 分类、UDP 对端、共享预算）并更新 2 条。

已知限制：`std` 的 `getaddrinfo` 不可中断，取消是协作式的；系统解析器卡死时旧轮次线程会占住共享预算直到其返回，靠 60 s 整轮预算兜底。

### [P2][F7] HTTP 与 UDP 探测存在不准确的在线判定

采纳。HTTP 最终状态分类：2xx 在线；无可跟随后继的最终 3xx 离线并保留状态码；其余带编号非 2xx 为 `unexpected` 并保留状态码（`ureq::Error::Status` 同样归类）；传输失败/超时离线。UDP 校验应答对端等于本轮解析目标，并按目标地址族建立套接字。

与审查建议的偏差：没有把 `Error::Status(>=400)` 改成 `offline`。契约 `client.md` 与前端把「收到非 2xx」表达为 `unexpected`（并显示状态码），改成离线需同时改契约与前端，属于语义变更而非本次缺陷修复，故保留 `unexpected`。

验证：`a_new_list_resets_results_and_schedules_a_round` 覆盖 500/304 分类与状态码；UDP 对端不符判离线的用例。

### [P3][F8] `Published.beat` 没有消费者，服务视图在无关引擎事件中重复构造

部分采纳。删除 `BeatInput`、`Published.beat` 及其导出与构造（全仓确认无读取者），心跳参数继续由 `beat_request` 独立取样。服务视图改为在清单或结果变化时重建，其它引擎事件直接复用缓存，不再每次重查/重建。

未采纳到底：`Published.services` 仍是面板直接读取的所有权字段，改成 `Arc<ServicesView>` 需要同时调整 `crates/panel` 的构造与序列化；为单读点引入第二套共享所有权收益不足，发布时保留一次 clone。

### [P3][F9] EasyTier RPC 常量表保留未使用的 Go 对照项目并屏蔽整模块 dead code 检查

采纳。删除 `WIRE_VERSION`、`URL_FIELD_URL` 与模块级 `#![allow(dead_code)]`，模块说明改为「字段号按 EasyTier 的 proto 定义」，不再要求与旧 Go 原型逐条同步。`cargo check`/`clippy` 确认其余常量均被解码/编码路径或向量测试使用。

### [P3][F10] 日志内存队列容量超过所有生产读取路径的上限

采纳。`RING_LINES = TAIL_LINES = 200`，保留「先筛选后截断」；`Log` 注释改为实际行为（先内存后磁盘，磁盘写失败仍展示内存）。`docs/contract/client.md` 的面板表同步为 200 行。

## 清理（非审查项）

- Rust：删除 `mesh_state::Store::log_dir`（全仓唯一零引用的 pub 项）；删除 engine 未使用的 `rand`、state 未使用的 `libc` 依赖；`EngineHandle` 从 re-export 列表移除；`mesh_install::signing` 删除只被自有测试调用、生产走 `_with` 版本的 `verify_release`/`verify_manifest`，测试改调 `_with(RELEASE_PUBLIC_KEY, …)`。
- 文案：删除 17 条 Rust 源中零引用的 id（中英清单同步）。
- 前端：删除 `icons.ts` 四个未使用导出；`.dot-sep` 与 `.lat.latency-*` 两条重复规则提到 `base.css`；设置页「本地错误」统一为「本机错误」（与 `format.ts` 一致）；`ipv4Key`/`compareNodes` 取消导出，测试改用 `sortNodes` 的可观察行为。
- 目录：上游 EasyTier 源码树与图标构建中间产物改到 `.cache/`（`build/easytier.ps1`、`client/easytier/README.md`、图标脚本与前端注释同步）；mock 客户端移到 `.mock/mock-client`；根 `.gitignore` 增加 `/.mock/`、`/.cache/`、`/.dsh-notes/`；`dist/` 与 `.tmp/` 下过期产物已清理，`code-reviews/` 与 `.tmp/review`、`.tmp/new-ui` 保留。

## 构建与测试

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --all-targets -- -D warnings` | 通过，无告警 |
| `cargo test --workspace` | 全部通过（476 项，0 失败） |
| `pnpm typecheck` | 通过 |
| `pnpm test` | 19 项通过（原 20 项，删除一组直接调用内部比较器的用例） |
| `pnpm build` | 通过（css 28.99 kB / js 141.07 kB，gzip 53.33 kB） |
| `pnpm test:e2e` | 10 项通过 |
| `go build ./...` / `go vet ./...` / `go test -count=1 ./...`（server，未提交） | 通过 |

未自动验证：Linux 真机与 systemd、Windows UAC 提权与真实安装树、真实网络探测、线上设备行为、F3 的授权/部署政策部分。

## 未提交的关联改动

无：审查记录、本回应与上述改动同一次提交。`server/` 本轮挂起，保持原工作区状态不提交。
