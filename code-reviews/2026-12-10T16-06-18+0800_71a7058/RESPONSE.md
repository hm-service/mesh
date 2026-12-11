# 审查响应（文案轮）

| 项目 | 内容 |
| --- | --- |
| 对应审查 | [REVIEW.md](REVIEW.md)（`code-reviews/2026-12-10T16-06-18+0800_71a7058/`） |
| 被审提交 | `71a70587d07cb8c40c4d05a95bc00246a85fe9e5` |
| 响应时间 | 2026-12-11T13:45:00+08:00（Asia/Shanghai） |
| 处置结果 | F1–F39 全部处置（39/39），无拒绝项；7 条「偏好项」未动，留待裁量 |
| 结论 | 文案与实现/契约对齐，术语、标点、段落、界面文案与注释按条目收口；代码逻辑与契约字段未变 |

## 逐条响应

| 编号 | 结论 | 位置 | 做法与验证 |
| --- | --- | --- | --- |
| F1 工具链版本 | 已修 | `README.md:43-44` | Rust 1.100.1、Go 1.27.4，按 `rust-toolchain.toml` 与 `go.mod` 核对 |
| F2 设计变量位置 | 已修 | `server/DESIGN.md:20` | 改为 `frontend/src/styles/tokens.css`，并拆段（正文不超过 4 行） |
| F3 日志队列容量 | 已修 | `client/DESIGN.md:175` | `1024` → `200`，与 `engine/src/log.rs:28` 和 `docs/contract/client.md` 对齐 |
| F4 自启开关 | 已修 | `AGENTS.md:35-37`（本机、不入库） | 改为「只显示在不在，没有开关；启动时注册、主动退出时注销」 |
| F5 mermaid 示例 | 已修 | `build/README.md:88-94`（本机、不入库） | 补「标题必须带（slug）」与 `-Force`（序列图以外默认跳过），并按示例实测产出 `00-startup.svg` |
| F6 客户端板块数 | 已修 | `.tmp/new-ui/README.md:28`、`:32-34`（本机、不入库） | 四块 → 五块，路由补 `/admin/runtime` |
| F7 框架文档状态词 | 已修 | `.tmp/new-ui/README.md:109-110` | 改为「主控已连接」「仅节点可达」，与 `format.ts`、单测一致 |
| F8 build/ 位置 | 已修 | `client/README.md:35` | 改为「仓库根下不入库的 `build/`」 |
| F9 错误字段名 | 已修 | `server/text/lang/chinese.lang:5`、`english.lang:6` | `message` → `detail` |
| F10 安全文档收尾段 | 已修 | `docs/security.md:30-32` | 三件事拆开，收尾只留「控制面失陷的影响 + 工件真伪判据 + 链接」 |
| F11 令牌镜像重复 | 已修 | `.tmp/new-ui/README.md:84-86`、`:132`（本机、不入库） | 只在「3. 令牌」保留一处，其余写「见 3. 令牌」 |
| F12 口语「踢掉」 | 已修 | `DESIGN.md:28-29` | 改为「把公钥从可信列表移出，几秒内全网生效」 |
| F13 口语「人话」 | 已修 | `client/crates/core/src/probe.rs:71`、`DataView.vue:161` | 改为「可直接展示的失败原因」「表述为」 |
| F14 控制面四叫法 | 已修 | 两端前端与 `client/frontend/src/format.ts:33` | 品牌副标与 tooltip 统一「控制面」；注释写明「主控 / 节点」是界面短称；删掉与事实相反的「界面上不再出现」 |
| F15 VPN/数据面/节点 | 已修 | 两份 `.lang`、`tray.rs:59-61,427-428`、`engine/{control,views,tests}.rs`、`client/frontend` | 托盘改「节点已连接/连接中/未连接」；注释统一「数据面」；`types.ts`、`tokens.css` 同步；键名不变 |
| F16 内核五种叫法 | 已修 | 两份 `.lang`、`LogsView.vue:16`、`RuntimeView.vue`、`SettingsView.vue` | 运行时进程统一 `core`，产物写 `easytier-core`；界面分段与卡片标题改 `core` |
| F17 数据根/数据目录 | 已修 | `client/crates/text/lang/chinese.lang:55`、`english.lang:56` | 统一「数据根」 |
| F18 槽位三义 | 已修 | `server/frontend/src/api.ts:171`、`DeviceDetail.vue:289` | 提示改「另一台设备」，详情栏改「设备身份」 |
| F19 组/分类 | 已修 | `server/text/lang/chinese.lang:41-42`、`api/services_test.go:121`、`app/services_test.go:207,208,212` | 统一「组名」（字段 `category` 不动），测试断言同步 |
| F20 认领/登记/注册 | 已修 | `client .lang:272`、`NewDeviceDialog.vue`、`DevicesView.vue`、`api.ts`、`engine` 注释 | 统一「登记」；`SettingsView` 原有的「登记」保留 |
| F21 拓扑四说法 | 已修 | `client/frontend/src/format.ts:137-140`、`NavRail.vue`、`DataView.vue`、`e2e/routing.spec.ts:103` | 收敛为 `TOPOLOGY_UNKNOWN_TEXT`（「拓扑未知」）+ `TOPOLOGY_UNKNOWN_HINT`；「暂无节点数据」只在真无节点（含本机行）时出现；e2e 断言同步 |
| F22 半角引号 | 已修 | `.tmp/new-ui/README.md`（本机、不入库） | 全部改「」 |
| F23 半角冒号 | 已修 | `client/frontend/src/client.ts:187`、`DataView.vue:157` | 改全角「：」 |
| F24 句尾标点 | 已修 | `server .lang:10`、`client .lang:206,272` | api.text 与 error 类去句末「。」；同组统一 |
| F25 时间单位 | 已修 | `client/crates/text/lang/chinese.lang:184,239,297` + 文件头规则 | 面向用户的 text/error 类统一「{n} 秒」，日志类保留「{n}s」；规则写进清单头注释 |
| F26 整屏单段 | 已修 | `server/DESIGN.md:55-59,145-159`、`client/MODULES.md:196-202` | 只切段不改内容（MODULES 拼接后与原 408 字符逐字相等） |
| F27 改造历史 | 已修 | `.tmp/new-ui/README.md`（本机、不入库） | 删「原先/已实施/改动清单」，改写当前状态 |
| F28 PENDING 时间性叙述 | 已修 | `PENDING.md:15`（本机、不入库） | 删「本轮…」，改为状态事实 |
| F29 签发通道四处复制 | 已修 | `server/DESIGN.md:192`、`server/README.md:27-29`、`DESIGN.md:55-56`、`docs/security.md:36` | 以 `server/DESIGN.md` 第 7 节为权威，其余留结论 + 链接 |
| F30 副标题写死 test-net | 已修 | `server/frontend/src/components/DevicesView.vue:595` | 去掉环境名 |
| F31 自相矛盾 | 已修 | `server .lang:9`、`english.lang:10` | 补主语「控制面无法撤销凭据」 |
| F32 平台不匹配文案 | 已修 | `client/crates/text/lang/chinese.lang:60`、`english.lang:61`、`install/src/platform.rs:29` | 改通用、可行动文案；`compile_error!` 同源字面量同步（无占位符） |
| F33 界面出现仓库路径 | 已修 | `server/frontend/src/components/UpdatesView.vue:285,344` | 去掉 `server/tools/signpkg` 与 `build/publish.ps1`，改成发布私钥与验签结论 |
| F34 指代不明 | 已修 | `server/frontend/src/components/NewDeviceDialog.vue:136` | 改成主语明确的句子（与 F20 合并） |
| F35 尖括号占位符 | 已修 | `client/crates/text/lang/chinese.lang:206`、`english.lang:207` | 给出可执行命令与包来源的说明 |
| F36 注释与实现相反 | 已修 | `client/frontend/src/format.ts:6,33-34` | 改为真实约束（同一判定、措辞需同步；界面短称 主控/节点） |
| F37 演进叙述 | 已修 | `RuntimeView.vue:7-9`、`client/crates/client/src/cli.rs:199`、`core/src/thread.rs:400` | 删「原先/现在/旧实现」；`--token` 按代码实况写成「按未知参数拒绝，错误信息含参数名」（REVIEW 原建议与代码不符） |
| F38 以不入库的旧客户端为依据 | 已修 | `core/{lib,process,probe}.rs`、`state/lib.rs`、`engine/lib.rs`、`remote/lib.rs`、`install/signing.rs`、`client/src/cli.rs` | 文件头统一注明 `.client-prototype/` 是本机参考、不入库；`signing.rs` 改为与仓库内 `server/signing` 对照（该处参照物实际入库） |
| F39 测试注释中英混排 | 已修 | `server/api/api_test.go:326-327` | 改纯中文，保留 `provisionDevice` 函数名 |

## 连带处理（审查未单列、同一术语的残留）

| 位置 | 改动 |
| --- | --- |
| `server/text/README.md:22` | 「响应里的 message」→「detail」，与 F9 同源 |
| `client/crates/client/src/tray.rs`、`engine/{control,views,tests}.rs`、`client/frontend/src/api/types.ts` | 「主控平面」→「控制面」、「VPN」→「节点（数据面）」；注释与界面统一 |
| `server/frontend/src/format.ts`、`format.test.ts`、`DeviceRow.vue`、`style.css`、`styles/tokens.css` | 用户可见「VPN：通/不通/未知」→「节点：…」；tokens 镜像与客户端逐字同步（仅头部说明不同） |
| `client/frontend/src/views/RuntimeView.vue`、`SettingsView.vue` | 界面「内核」→「core」（F16 的同类残留） |
| `server/app/device.go:134` | 「等不到认领的槽位」→「等不到登记的设备」 |

## 未修项与说明

| 项 | 处置 | 理由 |
| --- | --- | --- |
| 7 条「偏好项」 | 未动 | 需产品/风格决策（两端整机状态词、加粗引导语、文档编号、句长、服务端两套连通说明、手机访问判断、DESIGN 演进叙述） |
| REVIEW F37 的 `--token` 建议 | 按代码实况改 | 代码没有 `--token` 特判，照建议写会引入假事实 |
| REVIEW F38 的 `signing.rs` 建议 | 改用行为/仓库内对照 | `server/signing` 实际入库，补 `.client-prototype` 说明会指错地方 |
| 本机不入库文件（`AGENTS.md`、`PENDING.md`、`build/README.md`、`.tmp/new-ui/README.md`） | 已改 | 这些是用户日常依据，改动不进 git 提交 |

## 构建与测试

| 命令 | 工作目录 | 结果 |
| --- | --- | --- |
| `pnpm typecheck` / `pnpm test` / `pnpm lint` / `pnpm format:check` | `client/frontend` | 全部 exit 0，单测 20 passed |
| `pnpm build` | `client/frontend` | 通过（70 modules） |
| `pnpm test:e2e` | `client/frontend` | 12 passed |
| `pnpm typecheck` / `pnpm test` / `pnpm lint` / `pnpm format:check` | `server/frontend` | 全部 exit 0，单测 55 passed |
| `cargo fmt --all -- --check` | `client` | exit 0 |
| `cargo check --workspace --all-targets` | `client` | exit 0 |
| `cargo test -p mesh-text -p mesh-install` | `client` | exit 0（文本 14、安装 48） |
| `go build ./...` | `server` | exit 0 |
| `go test ./... -count=1` | `server` | 全部包 ok |
| `gofmt -l .` | `server` | 无输出 |

## 未验证项

- 未跑 `cargo test --all` 全 workspace（改动只涉及注释与文案值，`cargo check` 与受影响 crate 的测试已跑）；CI 的 `cargo clippy --all-targets -- -D warnings` 未在本地跑。
- 未重新编译客户端二进制与安装包：注释与 `.lang` 值改动要等下一次 `cargo build` / 出包才进入产物。
- 未做视觉回归：`LogsView` 来源分段「内核」→「core」、运行信息卡片标题同理，宽度变化未截图比对。
- 未部署、未发版。
