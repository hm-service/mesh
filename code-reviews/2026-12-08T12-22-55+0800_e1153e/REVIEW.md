# 全仓交叉审查（主线：注释、清理与整洁）

| 项目 | 内容 |
| --- | --- |
| 被审提交 | `e1153e019a69af47e692a315f67f9cf2ab690221`（`e1153e`），提交时间 2026-12-08 12:22:39 +0800 |
| 分支 | `main` |
| 审查时间 | 2026-12-08T12:22:55+08:00（Asia/Shanghai，UTC+8） |
| 审查范围 | `client/`（十个 Rust crate、`frontend/`、`easytier/` 补丁）与 `server/`（Go 控制面、Vue 管理面板），外加 `docs/contract/` 中描述两端的章节；按用户指定以**注释一致性、死代码残留、重复实现、命名与格式噪声**为主线，缺陷/实现/资源管理只列可从代码证明的问题。排除 `build/`、`dist/`、`.tmp/`、`.cache/`、`.client-prototype/`、`code-reviews/`、`node_modules/`、`target/`。 |
| 开始审查时工作区 | 干净：`git status --short` 无输出，`git rev-parse HEAD` = 被审提交 |
| 上一轮记录 | 根仓库 `code-reviews/` 无历史；此前两轮分别在 `client/code-reviews/2026-12-04T18-25-57+0800_148c7a` 与 `server/code-reviews/2026-12-04T18-25-57+0800_4d6270`，复核见下方专节 |
| 方法 | 通读 `e1153e` 的 14 个文件 diff；通读 `client/frontend/src` 全部 25 个文件；grep 交叉核对注释/常量/类名/令牌；`client/crates/panel` 逐个模块读文件头与该 diff 相关段；服务端前端抽查样式与注释镜像；未逐行通读十个 Rust crate |

## 结论

本轮未发现 P0/P1/P2。共 **15 条 P3**，全部落在用户指定的注释与整洁维度：三条是本提交自己引入的残留（`StatusPill` 删除后遗留的 `.pill` 规则、右栏删除后遗留的 `--rail*` 令牌、`RuntimeView` 注释与实现不符），其余是历史遗留的注释失准、重复实现、死引用与格式噪声。

构建与测试全部通过（`pnpm typecheck` 两端、客户端单测 20 项与 e2e 11 项、服务端单测 55 项、`go build ./...`、`go test ./...`），见文末验证记录。

## 本轮差异

`e1153e` 之前 9 个提交里只有 CI 文案与 README 重写（`98f4ac7`、`66059ef`、`86c7be1`、`2ddaea9`、`742d17c`、`3f504ff`、`b94936e`、`4aee004`），后端与 Rust 无改动；被审提交只动客户端前端 12 个文件与两端 `tokens.css`：

| 组 | 内容 | 与本轮发现的关系 |
| --- | --- | --- |
| 导航改版 | 删 `AppBar.vue`/`StatusPill.vue`，新增 `NavRail.vue`/`NavIcon.vue`，`App.vue` 改左右网格 | 遗留 `.pill`（F3）、`--rail*`（F2）、跨端注释失准（F9）、重复动作（F10） |
| 运行信息页 | 新增 `RuntimeView.vue`，从 `DataView.vue` 右栏搬出身份与运行 | 注释数量/来源不符（F4）、tooltip 丢失（F14）、`DataView` 注释残留（F8） |
| 样式与路由 | `tokens.css` 补 `--nav-*`（两端），路由加 `/admin/runtime`，e2e 加用例 | tokens 注释（F2）、契约未同步（F12） |

## 上一轮修复复核

复核方式：按上一轮编号对照当前源码位置静态检查；客户端项另跑单测与 e2e 回归，服务端项另跑 `go test`。上轮为两个独立仓库的历史轮次，本轮是单仓库合并后的首次全仓审查。

### 客户端上一轮（`client/code-reviews/2026-12-04T18-25-57+0800_148c7a`）

| 编号 | 结论 | 依据 |
| --- | --- | --- |
| F1 拓扑重复放置 | 成立 | `topology.ts:51-93` 已改为「一个 IP 只能有一个父」：`link()` 先判 `parent.has(ip)` 直接复用，勾选节点的 hop 不改写父；`Topology` 注释明确不变量，单测存在 |
| F2 服务页延迟配色被覆盖 | 成立 | `ServicesView.vue:191-194` 用 `.lat` + `latency-*`，本文件已无 scoped `.lat`；颜色只来自 `base.css:53-58` |
| F3 「最近事件」死链 | 成立 | `git grep 'events' client/frontend/src client/crates/panel/src client/crates/engine/src/log.rs` 为空 |
| F4 `useClient()` 无消费者成员 | 成立 | `client.ts:182-184` 只返回 7 项；`status` 计算值与 `Status` 导入已删 |
| F5 `AppBar.subtitle` | 消失 | 组件在本提交删除，问题随之消失；但 `.pill` 样式成为新的死代码，见 F3 |
| F6 `TopologyView` 死变量 `chain` | 成立 | 全仓无 `void chain` / `const chain` |
| F7 四条无命中选择器 | 部分成立 | `.pill.pending .lamp`、`.kv dd.danger`、`.section>header .end` 已无；`.notice.warn` 仍保留，但服务端模板确实在用（`server/frontend/src/style.css:277` 的注释与用法），按镜像约定可接受 |
| F8 scoped 死规则 | 成立 | `SettingsView.vue:319-321` 只剩 `online/degraded/rejected/error`，无 `full`、无 scoped `@keyframes`；`DataView` 无 `.plane.quiet` |
| F9 无规则 class | 成立 | `SettingsView.vue:219` 为 `<div class="view">`，无 `scroll`/`state-title` |
| F10 四个零引用令牌 | 成立但有新残留 | `--appbar`、`--sidebar`、`--tabbar`、`--touch` 已删；`--rail`/`--rail-tight` 当时保留（客户端右栏仍在用），本提交删右栏后变成零引用，见 F2 |
| F11 未知 `/api/*` 回落 200 HTML | 成立 | `client/crates/panel/src/tests.rs:256` 已有 `/api/no-such` 用例，`router.rs:260` 先匹配 API 再走 SPA 兜底 |
| F12 注释与实现不符 | 部分成立 | `http.rs:4-5` 已改「1 秒」、`guard.rs` 已合并成「Bearer 是 `/api` 身份」、`vite.config.ts:4-5` 已改 `include_dir!`；面板模块仍以 Go 面板为参照，见 F11；`lib.rs:47` 与 MODULES.md 3.7 自相矛盾，见 F11 |
| F13 契约路径过期 | 部分成立 | `docs/contract/client.md:110-117` 路径已更新为 `/admin/*`，但板块数仍写「四个」且缺 `runtime`，见 F12 |

### 服务端上一轮（`server/code-reviews/2026-12-04T18-25-57+0800_4d6270`，抽查）

| 编号 | 结论 | 依据 |
| --- | --- | --- |
| F1 发布状态只取一次 | 成立 | `App.vue:131-152` 有 `refreshReleases()` 重试入口，`enterConsole` 登录后取一次 |
| F2 新建设备对话框 busy 可关闭 | 成立 | `NewDeviceDialog.vue:37-46,76` 关闭与 Escape 均判 `busy`，`locked` 期间允许关闭 |
| F3 日志轮询无代次保护 | 成立 | `LogsView.vue:34,46` 明确丢弃被更新请求取代的旧响应 |
| F5 base.css/style.css 重复规则 | 成立 | `style.css:10` 只补 `html` 的两项，不再重复 `*`/`body`/`.page-head` |
| F6 三条失效规则 | 成立 | `style.css` 已无 `.edit-form` 等 |
| F8 无调用者的 `api.setDeviceGroup` | 成立 | 全仓 0 命中 |
| F4/F7 镜像原语与令牌保留 | 维持原处置 | `server/frontend/src/styles/base.css:1-6` 已写明服务端消费子集；但把 `.pill` 归为「客户端专用」已不成立，见 F3 |
| F9–F15 | 未逐条复核 | 本轮主线为注释与整洁，服务端前端只抽查样式与注释；上轮探针未复跑（见「未验证项」） |

## 发现

### [P3][F1] 侧栏的节点摘要来自首帧「路由未就绪」时的默认网络页请求，注释却写成「最近一次的结果」

**位置** [App.vue:37-41](../../client/frontend/src/App.vue#L37)（`onMounted` 里先 `refresh()` 再 `startPolling()`）、[client.ts:52-75](../../client/frontend/src/client.ts#L52)（只有 `view === "network"` 分支写 `nodes`）、[router.ts:61-64](../../client/frontend/src/router.ts#L61)（路由名不是板块时回退 `DEFAULT_TAB`，即 `network`）、[NavRail.vue:47](../../client/frontend/src/components/NavRail.vue#L47)、[NavRail.vue:62-67](../../client/frontend/src/components/NavRail.vue#L62)。

**触发条件** 直接从书签或深链接打开非网络页：`/admin/runtime`、`/admin/log`、`/admin/service`、`/admin/config`。

**实际结果** `App.vue` 挂载时立即 `refresh()`，此时 `router.currentRoute` 尚未从 `START_LOCATION` 解析出来，`view` 计算值回退为 `network`，于是 `fetchOnce` 走网络页分支拉了一次 `GET /api/dashboard`；随后路由才变成 `runtime`，之后的刷新只取 `/api/snapshot`。探针 [scripts/probe-navrail-deeplink.mjs](scripts/probe-navrail-deeplink.mjs) 在 `/admin/runtime` 上记录到的请求序列是：

```
/api/dashboard   首次刷新误按网络页取数
/api/snapshot    之后每秒一次
```

侧栏因此显示「1 台在线 · 12.5 ms 平均延迟」。也就是说，侧栏在非网络页可用**依赖这次时序巧合**；任何让首帧刷新发生在 `router.isReady()` 之后的改动（这是最常见的修法）都会让 `nodes` 一直是 `null`，侧栏长期停在「节点数据未知」（62-63 行），而注释（47 行）声明的是「节点表在非网络页不刷新，这里显示最近一次的结果」——注释描述的行为并不是实现实际发生的行为。

**修法建议** 二选一并把注释写成实现：①在 `refresh()` 前 `await router.isReady()`，同时让首帧或每次刷新都取一次 `dashboard`（节点表是侧栏的输入，不再属于网络页专属）；②保持按页取数，但让 `NavRail` 明确渲染「本页不取节点数据」而不是「节点数据未知」。补一条 e2e：直接打开 `/admin/runtime`，断言侧栏不是「节点数据未知」。

### [P3][F2] 右栏删除后 `--rail`/`--rail-tight` 两端零引用，注释仍在描述已不存在的两栏布局

**位置** [client/frontend/src/styles/tokens.css:57-64](../../client/frontend/src/styles/tokens.css#L57)、[server/frontend/src/styles/tokens.css:63-70](../../server/frontend/src/styles/tokens.css#L63)、使用方 [NavRail.vue:135](../../client/frontend/src/components/NavRail.vue#L135)。

**触发条件** 静态检查。

**实际结果** 审计脚本 [scripts/audit-tidiness.mjs](scripts/audit-tidiness.mjs) 的 `var(--name)` 精确计数：客户端未引用令牌只有 `--rail`、`--rail-tight`；服务端未引用的是这四个（`--nav-*` 属镜像保留，可接受）。本提交删掉了 `DataView` 的右栏（`--rail` 的唯一消费者），却留下了 59-61 行的令牌与注释「窗口收到 1100 以下时右栏让出的宽度：两栏仍并排，只是右栏更窄」，以及 57 行注释「骨架尺寸：两端页头同高」——客户端已经没有页头，`--appbar-desktop` 现在只用于侧栏品牌行高度（`NavRail.vue:135`），含义与服务端页头高度已经不是同一件事。服务端镜像注释仍写「其余（骨架尺寸里的 `--rail*` 等）是客户端专用」，也不再成立。

**修法建议** 两端同步删除 `--rail`/`--rail-tight` 与对应注释；`--appbar-desktop` 要么改名（如 `--topbar` / `--rail-brand`）并两端各用各的，要么补注释说明「服务端是页头高度、客户端是侧栏品牌行高度」；服务端 tokens 文件头的「客户端专用」清单同步更新。

### [P3][F3] `StatusPill` 删除后 `.pill` 三条规则与注释成为死代码，服务端镜像注释仍称其为「客户端专用」

**位置** [client/frontend/src/styles/base.css:68-71](../../client/frontend/src/styles/base.css#L68)、[server/frontend/src/styles/base.css:5](../../server/frontend/src/styles/base.css#L5) 与 [:74-76](../../server/frontend/src/styles/base.css#L74)、[server/frontend/src/style.css:3](../../server/frontend/src/style.css#L3)。

**触发条件** 静态检查。

**实际结果** 本提交删除 `StatusPill.vue` 后，`git grep 'class="pill' client server` 两端均为 0 命中；`.pill`/`.pill.half`/`.pill.none` 已无消费者，但 `base.css:68` 的注释仍写「整条界面只有这一个全局状态位」，描述的是一个已经不存在的组件。服务端镜像注释把 `.pill` 列入「客户端专用」，而客户端本提交之后也不再使用它；`style.css:3` 的样式分层说明同样还列着「胶囊」。

**修法建议** 两端同步删除 `.pill` 三条规则与那段注释，并更新服务端 `base.css`/`style.css` 的说明文字。若以后还需要全局状态位，等有组件消费时再加。

### [P3][F4] `RuntimeView` 头部注释把四张卡写成五段，并称其中两块来自设置页（实际全部来自网络页右栏）

**位置** [RuntimeView.vue:6-9](../../client/frontend/src/views/RuntimeView.vue#L6)（注释）、[RuntimeView.vue:119-184](../../client/frontend/src/views/RuntimeView.vue#L119)（模板）。

**触发条件** 对照注释与模板/父提交历史。

**实际结果** 注释写「按『网络 / 身份 / 内核 / 配置 / 客户端』分开成页」，是五段；模板只有四张常驻卡：网络（120 行）、身份（132 行）、内核（150 行）、配置与客户端（162 行），再加条件出现的「最近错误」（179 行）。同一文件 119 行的注释又写「最后内核、配置与客户端」，与 8 行自相矛盾。

注释还称「原先是网络页右栏加设置页的两块」。父提交 `e1153e^` 的 `DataView.vue` 右栏确有「网络 / 身份 / 运行」三节（`git show e1153e^:client/frontend/src/views/DataView.vue`），而设置页在父提交只有「连接 / 开机自启 / 删除本地配置」三张卡，`git log -S '认证方式' -- client/frontend/src/views/SettingsView.vue` 为空——身份与运行从未出现在设置页。提交说明「身份与运行从设置页搬到独立板块」与代码历史同样不符。

**修法建议** 注释改成「原先是网络页右栏的『网络 / 身份 / 运行』三节，现拆成四张卡」，数量按四张写；提交说明已入库，可在后续提交或 `PENDING.md` 中校正（本审查不改文档）。

### [P3][F5] 面板 API 路由数注释过期：写 10 个，实际 9 个

**位置** [client/crates/panel/src/lib.rs:1](../../client/crates/panel/src/lib.rs#L1)、[client/MODULES.md:173](../../client/MODULES.md#L173)、对照 [router.rs:127-155](../../client/crates/panel/src/router.rs#L127)。

**触发条件** 静态检查。

**实际结果** `lib.rs:1` 写「10 个 /api 路由」，`MODULES.md:173` 写「10 个 `/api` 路由加 `GET /`」；`ApiRoute` 枚举与 `from_path` 实际只有 9 条（snapshot、services、dashboard、logs、settings、reset、update、reconnect、quit），`router.rs:127` 自己写的是「九个 /api 路由」。「10」是删除 `/api/events` 之前的口径（上一轮 F3 清掉了事件链），两处注释没有跟着改。

**修法建议** 两处统一为「九个」；更稳的写法是不写数字（「/api 路由：路径在 `from_path` 里映射」），避免下次增删再过期。

### [P3][F6] `router.rs` 的「自启开关请求体上限（Go 的 4KiB）」是无主的悬空注释，`http.rs` 仍在引用这个不存在的上限

**位置** [client/crates/panel/src/router.rs:25-30](../../client/crates/panel/src/router.rs#L25)、[client/crates/panel/src/http.rs:21-23](../../client/crates/panel/src/http.rs#L21)。

**触发条件** 静态检查。

**实际结果** `router.rs:27` 的 `/// 自启开关请求体上限（Go 的 4KiB）。` 后面没有对应常量，这段 doc comment 被 Rust 合并到下一个条目 `UPDATE_REPLY_TIMEOUT` 上，读起来像「等引擎回复应用更新的上限」还有两条说明；全仓已无 4KiB 限制实现（只有 `SETTINGS_LIMIT: 64KiB`），自启开关本身也已经从面板移除（`SettingsView.vue:146,287` 说明只有只读状态）。`http.rs:21` 仍写「路由自己按 64KiB / 4KiB 限」。

**修法建议** 删除 `router.rs:27` 的悬空注释；`http.rs:21` 改为「按 64KiB 限」，或在确实还要自启开关写入时把常量补回来。

### [P3][F7] `icons.ts` 声称所有线性图标 1.7 描边，实际有 1.55/1.8/1.9；`MARK_RECT.fill` 与 `MARK_PLATE` 重复且无消费者

**位置** [client/frontend/src/icons.ts:1-12](../../client/frontend/src/icons.ts#L1)、[BrandMark.vue:11-13](../../client/frontend/src/components/BrandMark.vue#L11)、[DataView.vue:307](../../client/frontend/src/views/DataView.vue#L307) 与 [:370](../../client/frontend/src/views/DataView.vue#L370)、[NavIcon.vue:36](../../client/frontend/src/components/NavIcon.vue#L36)。

**触发条件** 静态检查。

**实际结果** `icons.ts:1` 注释写「面板里所有线性图标共用一套画法：24 的框、1.7 描边，圆角端点」，但实际描边是：`BrandMark` 1.55、`DataView` 排序图标 1.9、行展开箭头 1.8、`NavIcon` 1.7（写在自身 CSS 里）。另：`MARK_RECT` 自带 `fill: "#131C2E"`，与紧邻的 `MARK_PLATE = "#131C2E"` 是同一个颜色写两遍；`BrandMark` 用 `MARK_PLATE` 作 `:fill`，`MARK_RECT.fill` 没有任何读取者。

**修法建议** 注释按实际写成「24 的框、1.6–1.9 描边（按图形微调）」或统一到一档；删除 `MARK_RECT.fill`（颜色只留 `MARK_PLATE` 一个来源），`BrandMark` 保持现在的用法即可。

### [P3][F8] `DataView` 的注释与实际代码错位、重复、描述已删行为

**位置** [DataView.vue:30-31](../../client/frontend/src/views/DataView.vue#L30)、[:199](../../client/frontend/src/views/DataView.vue#L199)、[:402](../../client/frontend/src/views/DataView.vue#L402)、[:424-425](../../client/frontend/src/views/DataView.vue#L424)、[:455](../../client/frontend/src/views/DataView.vue#L455)。

**触发条件** 静态检查。

**实际结果**

- 30-31 行「两个平面各自的三态。判据在引擎里…面板只负责把它说成人话」描述的是 179-201 行的 `lampOf`/`meshLamp`/`vpnLamp`，却挂在 33 行「节点区域的两种呈现」之前，读者会误以为它说的是节点表。
- 424 行「这里显式给行高上限，避免任何父级的伸缩把它拉长」下面 426 行的 `.nodes{display:block;width:100%;overflow-y:auto;…}` 没有任何 `height`/`max-height`；真正的上限在 401 行 `.column>.nodes{max-height:100%}`。
- 402 行与 455 行两条注释都在解释「拓扑图吃掉主区剩余高度」，内容重复。
- 199 行「取代原来那行『主控面 通』的小字」引用的是已删除的界面文案，属于历史说明而非不变量。

**修法建议** 30-31 行移到 179 行前；424 行删除或改成真实约束（「上限由 `.column>.nodes` 的 `max-height:100%` 给」）；删掉 455 行重复注释；199 行只保留当前语义（「两个平面的结论」）。

### [P3][F9] 跨端与历史参照注释在本提交后失准

**位置** [server/frontend/src/style.css:52](../../server/frontend/src/style.css#L52)、[LogsView.vue:22](../../client/frontend/src/views/LogsView.vue#L22)。

**触发条件** 静态检查。

**实际结果** 服务端注释写「顶部横向 tab：与客户端顶栏是同一枚分段控件，项高与内边距也照客户端那一份取」，但本提交已删除客户端 `AppBar` 与那枚分段控件，客户端导航改为侧栏行；这条跨端依据已不存在。`LogsView` 的 `sourceOf` 注释「历史上有过别的来源名，一并归到这里」同样以已删除的来源名为理由，现在的实现只是「非 `app` 一律归 `core`」，注释没有表达出现在为什么可以这样做。

**修法建议** 服务端注释改成自洽描述（「服务端顶栏的分段控件」并给出现取值）；`sourceOf` 注释改成不变量（「后端只会写 `app` 与 `core`，其它来源按 core 归类」），不写历史。

### [P3][F10] 同一动作/判断在多个文件各写一份

**位置**

- `onReconnect`：[NavRail.vue:84-90](../../client/frontend/src/components/NavRail.vue#L84) 与 [DataView.vue:123-129](../../client/frontend/src/views/DataView.vue#L123) 逐字相同；网络页上因此同时出现侧栏与页头两个「重新连接」按钮。
- `refresh(true)` 的 busy 包装：[DataView.vue:112-121](../../client/frontend/src/views/DataView.vue#L112)、[ServicesView.vue:142-149](../../client/frontend/src/views/ServicesView.vue#L142)、[LogsView.vue:100-107](../../client/frontend/src/views/LogsView.vue#L100) 三份。
- 时间格式化：[ServicesView.vue:53-55](../../client/frontend/src/views/ServicesView.vue#L53) 的 `clock()` 与 [format.ts:83-86](../../client/frontend/src/format.ts#L83) 的 `clockTime()` 实现相同。
- 公网 IP「探测中」判断：[NavRail.vue:39-44](../../client/frontend/src/components/NavRail.vue#L39) 与 [RuntimeView.vue:21-27](../../client/frontend/src/views/RuntimeView.vue#L21)。
- 最近错误表达式：[SettingsView.vue:93](../../client/frontend/src/views/SettingsView.vue#L93) 与 [RuntimeView.vue:112](../../client/frontend/src/views/RuntimeView.vue#L112) 都是 `snapshot.value?.lastError.trim() ?? ""`。

**触发条件** 静态检查。

**实际结果** 同一规则有两三份实现，后续修一处漏一处时行为会分叉；`ServicesView` 绕开 `format.ts` 自己写时间格式化，也与「格式化统一在 format.ts」的既有约定（`docs/contract/client.md:119`）相悖。

**修法建议** `onReconnect` 收进 `client.ts` 或一个 actions 模块；busy 包装可提成一个组合式（如 `useManualRefresh()`）；`ServicesView` 直接用 `clockTime`；公网 IP 文案与 `lastError` 各抽一个 `format` 函数（或 `client.ts` 的计算值），三处引用同一份。

### [P3][F11] `mesh-panel` 模块注释以仓库里不存在的 Go 面板为参照，并与 `MODULES.md` 自相矛盾

**位置** [client/crates/panel/src/lib.rs:1-4](../../client/crates/panel/src/lib.rs#L1)、[:42](../../client/crates/panel/src/lib.rs#L42)、[:47-49](../../client/crates/panel/src/lib.rs#L47)、[tests.rs:4](../../client/crates/panel/src/tests.rs#L4)、[router.rs:1](../../client/crates/panel/src/router.rs#L1)、[assets.rs:12](../../client/crates/panel/src/assets.rs#L12) 与 [:54](../../client/crates/panel/src/assets.rs#L54)、[guard.rs:13](../../client/crates/panel/src/guard.rs#L13)、[http.rs:25](../../client/crates/panel/src/http.rs#L25)。

**触发条件** 静态检查。

**实际结果** 这些注释把判据与实现说成「对应 Go 的 `internal/uits` / `web.go` / `handleStatic` / `listenPanel` / `Server.quit`」，但仓库里没有 Go 面板：`git grep 'internal/uits'` 只命中注释本身，`.client-prototype/` 按约定不入库、本机读者才能看到。更具体的一处：`lib.rs:47` 写「与 MODULES.md 3.7 的签名差异：多一个 quit」，而 `MODULES.md:182` 已经写明「退出动作在构造面板时一并注入」，两条说明互相矛盾，读者无法判断以谁为准。

**修法建议** 要么把「同 Go」换成行为描述（「Host 必须是回环、`/api` 必须带 Bearer 令牌」），要么在文件头注明参照对象是 `.client-prototype/`（本机参考、不入库）；`lib.rs:47` 的差异说明删除或改成「已与 MODULES.md 3.7 同步」。

### [P3][F12] 契约文档仍写「四个板块」，新增的 `/admin/runtime` 未登记

**位置** [docs/contract/client.md:110-117](../../docs/contract/client.md#L110)，对照 [router.ts:14-20](../../client/frontend/src/router.ts#L14) 与 [:30-34](../../client/frontend/src/router.ts#L30)。

**触发条件** 对照阅读契约与实现。

**实际结果** 契约写「四个板块各有路径」，表格只列 `network`/`service`/`log`/`config`；实现已有五个板块，`/admin/runtime` 是新增页。AGENTS 的「契约先改文档」要求线上行为与面板路由以 `docs/contract/` 为唯一出处，本提交直接改了路由与界面而没有同步契约。

**修法建议** 契约改为五个板块并补一行：`运行信息 | /admin/runtime | 身份、网络位置、内核与配置的只读快照，随 1 s 快照刷新`。若同时维护 `docs/README.md` 的验收命令，一并检查是否需要覆盖新路径。

### [P3][F13] 客户端唯一使用裸十六进制色值的视图：`TopologyView` 里的裸色值、令牌外字号与重复 `.tag` 定义

**位置** [TopologyView.vue:306-323](../../client/frontend/src/views/TopologyView.vue#L306)、[:339](../../client/frontend/src/views/TopologyView.vue#L339)、[:357-366](../../client/frontend/src/views/TopologyView.vue#L357)、[:372](../../client/frontend/src/views/TopologyView.vue#L372)。

**触发条件** 静态检查。

**实际结果** 372 行 `border-top-color:#cbd5e1` 是 `views/` 下唯一一处裸十六进制色值（其余视图的颜色都走 `--*` 令牌或 `rgba()` 半透明变体）；306-323、339、357-366 行使用 `10.5px`/`11px`/`12px`/`12.5px`/`13px`/`14px` 等裸字号与裸间距，而 `tokens.css:51` 明确写「两端不再各有一套 10.5/11.5/12.5」、`base.css` 也只用 `--fs-*`。320 行的本地 `.tag` 还在重复定义 `base.css:74` 的胶囊形状（字号、内边距、圆角），只保留颜色差异即可。AGENTS「UI 走 `.tmp/new-ui/` 那套框架」要求颜色/间距/字号一律取变量，客户端其余视图都已照做。

**修法建议** `#cbd5e1` 换成 `--faint`/`--line` 一类令牌；字号落到 `--fs-xs`/`--fs-sm`/`--fs`，间距用 `--s*`；`.tag` 只覆盖必要的差异（或直接使用 base 的 `.tag` 尺寸）。

### [P3][F14] 身份/网络字段从右栏搬进 `RuntimeView` 时丢了 `title`，长值被省略号截断后无法查看

**位置** [RuntimeView.vue:124-125](../../client/frontend/src/views/RuntimeView.vue#L124)、[:136](../../client/frontend/src/views/RuntimeView.vue#L136)、[base.css:114](../../client/frontend/src/styles/base.css#L114)，对照父提交 `git show e1153e^:client/frontend/src/views/DataView.vue` 右栏的 `:title="snapshot?.localIp || ''"` / `:title="snapshot?.hostname || ''"`。

**触发条件** 设备名或内网地址较长（自定义 hostname、IPv4 以外形式），窗口较窄。

**实际结果** `.kv dd` 是 `white-space:nowrap;overflow:hidden;text-overflow:ellipsis`，旧右栏给内网 IP 与设备名挂了 `title`，新页的「网络名」「内网 IP」「设备名」三个 `dd` 没有 `title`；值被截断后用户没有任何办法看到完整内容（公网 IP、NAT 反而保留了 `title`）。

**修法建议** 给这三个 `dd` 补 `:title="networkName"` / `:title="localIp"` / `:title="hostname"`，与同页其它字段保持一致；或在 `.kv dd` 上统一给 `title`。

### [P3][F15] 格式与噪声：本提交删除代码块后留下连续空行、文件末尾缺换行、无效重复声明

**位置** [DataView.vue:63](../../client/frontend/src/views/DataView.vue#L63)、[:142](../../client/frontend/src/views/DataView.vue#L142)、[:177](../../client/frontend/src/views/DataView.vue#L177)；[SettingsView.vue:364](../../client/frontend/src/views/SettingsView.vue#L364)；[NavRail.vue:172](../../client/frontend/src/components/NavRail.vue#L172)、[:175-178](../../client/frontend/src/components/NavRail.vue#L175)；[client.ts:33](../../client/frontend/src/client.ts#L33)；[format.ts:2-3](../../client/frontend/src/format.ts#L2)。

**触发条件** 静态检查（连续空行用脚本按「连续两个空行」统计，换行看 `git show` 的 `No newline at end of file` 标记）。

**实际结果** 父提交 `DataView.vue` 有 3 处连续空行，现在有 6 处：删除身份/运行相关代码块后在 63、142、177 行各留下一个多余空行；`SettingsView.vue` 末尾 `</style>` 没有换行（本提交的 diff 带 `No newline at end of file`）；`NavRail.vue:177` 的 `.id-grid{font-size:var(--fs-xs)}` 与基础规则同名同值、属于无效声明；`NavRail.vue:172` 的 `.nav-list::-webkit-scrollbar{width:8px}` 只设宽度，与其它滚动区统一使用 `scrollbar-gutter:stable` 的做法不一致；`client.ts:33` 行尾多余空格与 `format.ts:2-3` 的连续空行是既有噪声，顺手可清。

**修法建议** 删多余空行、补 `SettingsView.vue` 末尾换行、删媒体查询里的重复声明（滚动条规则若要保留，写明原因并补齐与其它滚动区一致的处理），同时清理行尾空格。

## 待确认

1. 侧栏「服务」计数只在服务页拉取（`client.ts:66-72`），离开服务页后会长期停在最后一次的数字；`NavRail.vue:47` 的注释已声明「显示最近一次」，这属于产品意图还是需要在全页刷新，需确认（与 F1 同源）。
2. 拓扑页默认全选只在首次拿到节点时落一次（`TopologyView.vue:31-39` 的 `seeded`），之后新加入的节点不会自动出现在图上，这是上一轮延续下来的待确认项，本轮未计 findings。
3. 服务端管理面板上一轮 F4–F15（镜像原语、无障碍、favicon 缓存、草稿丢失、鉴权遍历清单）本轮只抽查了 F1/F2/F3/F5/F6/F8，其余未逐条复跑上轮探针；下一轮若要闭环，需补跑 `server/code-reviews/2026-12-04T18-25-57+0800_4d6270/scripts/` 下的探针。
4. `client/docs/` 与 `client/README.md` 没有面板板块清单，`/admin/runtime` 是否需要写进客户端文档（本轮只确认了 `docs/contract/client.md` 缺登记，见 F12）。
5. 面板模块大量以 `.client-prototype/`（本机参考、不入库）里的 Go 实现为参照（F11）；如果这些参照是有意保留的设计说明，需要在文件头写明参照物不在仓库内，否则建议改写成行为描述。
6. `docs/contract/client.md:117` 仍写设置页「与网络页共享 1 s 快照」，本提交后设置页与运行信息页仍然只取 `/api/snapshot`，行为未变，但「与网络页共享」的表述在五板块语境下可以顺带改写（与 F12 一起做）。

## 构建与测试

均在本机 Windows 执行；pnpm 使用 `C:\Users\11717\AppData\Roaming\npm\pnpm.cmd`，Go 用 `C:\Program Files\Go\bin`，`GOPROXY=https://goproxy.cn,direct`。构建/测试只生成被 gitignore 的 `frontend/dist`、`e2e/.artifacts` 与 `target`，未修改任何被跟踪文件。

| 命令 | 工作目录 | 结果 |
| --- | --- | --- |
| `pnpm typecheck` | `client/frontend` | 通过，exit 0 |
| `pnpm typecheck` | `server/frontend` | 通过，exit 0 |
| `pnpm test` | `client/frontend` | 2 个文件 20 passed，exit 0 |
| `pnpm test:e2e` | `client/frontend` | 11 passed（4 workers，16.4 s），含新增的「运行信息页：四段只读信息」 |
| `pnpm test` | `server/frontend` | 4 个文件 55 passed，exit 0 |
| `go build ./...` | `server` | 通过，exit 0 |
| `go test ./...` | `server` | 全部包 ok（mesh-server、api、app、app/publish、builtin、core、db、httpx、logbuf、signing、text；`internal/*` 与 `tools/*` 无测试文件），exit 0 |
| `node code-reviews/2026-12-08T12-22-55+0800_e1153e/scripts/audit-tidiness.mjs client-frontend` | 仓库根 | 25 个文件；未引用令牌 `--rail`、`--rail-tight`；`unusedClasses` 中 `pill` 为真命中，其余（`on`、`latency-*`、`clickable`）是动态 class 拼接导致的误报 |
| `node code-reviews/2026-12-08T12-22-55+0800_e1153e/scripts/audit-tidiness.mjs server-frontend` | 仓库根 | 34 个文件；未引用令牌 `--rail`、`--rail-tight`、`--nav-desktop`、`--nav-tight`（后两个为镜像保留）；`pill` 同为真命中 |
| `node code-reviews/2026-12-08T12-22-55+0800_e1153e/scripts/probe-navrail-deeplink.mjs` | 仓库根 | 自起 vite dev（9246）+ Playwright 注入 `/api/**` 夹具；`/admin/runtime` 深链接下首个请求为 `/api/dashboard`，侧栏显示「1 台在线 · 12.5 ms 平均延迟」（F1 证据） |

脚本说明：`audit-tidiness.mjs` 用 `process.cwd()` 作为仓库根，需在仓库根执行；`probe-navrail-deeplink.mjs` 从 `client/frontend/package.json` 解析 `@playwright/test`，使用本机 Chrome（与 `playwright.config.ts` 的 `channel: chrome` 一致），退出时 `taskkill` 清理 vite 子进程。

## 未验证项

- **Rust 未验证**：未运行 `cargo check`/`cargo test`。本提交没有改 Rust；且 `mesh-panel` 依赖 `frontend/dist` 的 `include_dir!`，全量 cargo 首次编译成本高（按项目约定本轮跳过）。因此 F5/F6/F11 只做静态可证，未用编译告警佐证死代码。
- **`pnpm build` 未运行**：e2e 用 vite dev，未验证生产构建产物体积、`emptyOutDir` 与 `cargo build` 时嵌入 `dist` 的链路（均属既有链路，本提交未触及）。
- 未启动真实客户端与真实控制面；面板数据全部来自 e2e 夹具与探针注入，未接 `.mock/mock-client`。
- 未做视觉回归截图；1100 断点下侧栏窄一档（隐藏副标题、`--nav-tight`）只在代码层面确认，未在浏览器量宽。
- 服务端管理面板只跑单测与 Go 测试，未起管理面做浏览器验证。
- 未对线上设备做任何操作，未打包、未发布、未提交、未推送。

## 工作区

本轮唯一改动是新增本审查目录（`REVIEW.md` 与 `scripts/` 下两个脚本），`git status --short` 只有：

```
?? code-reviews/
```

未修改任何生产或测试代码。
