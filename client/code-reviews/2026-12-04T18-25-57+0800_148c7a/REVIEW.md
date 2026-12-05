# 客户端前端审查（面向前端，重点为死代码）

## 基线与范围

- 被审提交：`148c7af084d78908b94f1f9a23d644a997685106`（`148c7af`），分支 `main`。
- 审查时间：`2026-12-04T18:25:57+08:00`（Asia/Shanghai）。
- 审查开始时工作区状态：`git status --short` 为空输出，工作区干净；`git rev-parse HEAD` 为上述提交。
- 上一轮基线：`184d77982c18beec39e13c2caab34d5d596d7727`（[REVIEW](../2026-12-04T03-11-42+0800_184d77/REVIEW.md)、[RESPONSE](../2026-12-04T03-11-42+0800_184d77/RESPONSE.md)）。`git log --oneline 184d77..HEAD` 共 8 个提交：

| 提交 | 说明 | 与前端的关系 |
| --- | --- | --- |
| `436e8af` | 面板前端：令牌与组件化，标签页改为路由 | 前端结构重写；旧「最近事件」区块在此提交被删 |
| `ff417dc` | 面板：SPA 路由兜底，页面加载时刷新自启动 | `crates/panel` 静态服务与路由 |
| `bca46ca` | 客户端：地址解析改用 url，测试引入 proptest 与 insta | 无前端改动 |
| `5486c6e` | 上一轮审查修复（2026-12-04T03-11-42+0800_184d77） | 含前端死代码清理与样式去重，本轮逐项复核 |
| `ea13af8` | 修复 Linux 构建：launcher 停止失败归入 NotStopped | 无前端改动 |
| `6d3c66d` | 修复 Linux 测试：拉起用例的客户端补可执行位 | 无前端改动 |
| `68ee348` | 面板：日志 ERROR 行正文改红字，级别类名加 lv- 前缀 | `LogsView.vue` |
| `148c7af` | 面板：Web UI 路由统一加上 /admin 前缀，托盘按 /admin/ 打开 | `router.ts`、`crates/panel`、e2e |

- 审查范围：`frontend/`（22 个源文件：5 个视图、6 个组件、`router/client/format/icons`、`api/`、两套全局样式、e2e 与三份配置）；`crates/panel` 与前端直接相关的静态资源服务、SPA 兜底、路由分派、面板 URL 生成；根仓库 `docs/contract/client.md` 的「本地面板与托盘」章节（只读对照）。Rust 引擎与启动器不在本轮范围。
- 上一轮基线 `184d77` 早于 `436e8af`，因此这是「标签页改路由」后的首次全量前端审查；重点为死代码，其次为可证明的缺陷。
- 方法：逐文件读源码；模板/脚本与 CSS 选择器交叉对照（含动态 class 的生成字符串）；CSS 自定义属性按 `var(--name)` 精确计数；核对构建产物里的规则顺序；最后用两个 Playwright 探针在真实 Chrome 中复核两处可复现问题。未修改任何生产/测试代码，唯一新增为本目录（REVIEW.md 与 `scripts/`）。

## 上一轮修复复核（前端相关项）

| 上轮项 | 复核结论 |
| --- | --- |
| 清理 `icons.ts` 四个未使用导出（上轮 F8 清理项） | 成立。`ICON_STROKE`、`NAV_ICONS`、`EXTERNAL_ICON`、`COPY_ICON` 已删；现存 8 个导出全部有消费者（`BrandMark` 用 5 个标记常量，`DataView` 用 3 个图标路径）。 |
| `.dot-sep` 与 `.lat.latency-*` 去重到 `base.css` | **部分成立，且引入新问题**。DataView/LogsView 已无副本；但 ServicesView 留下 `.lat{color:var(--ink-2)}`，与全局配色同特异度且声明更晚，压掉了全部延迟配色 → 本轮 F2。 |
| 设置页「本地错误」统一为「本机错误」 | 成立。`git grep 本地错误` 无结果；`SettingsView.vue:67,102` 与 `format.ts:69` 一致。 |
| `ipv4Key`/`compareNodes` 取消导出，测试改走 `sortNodes` | 成立。两者已为模块私有；`format.test.ts` 只断言可观察行为。 |
| 注释里 `.tmp/mock-client` → `.mock/mock-client` | 成立，无 `.tmp/mock` 残留。 |
| 删除 `Published.beat`（上轮 F8） | 代码成立：`BeatInput` / `published.beat` 无残留。 |
| 日志窗口收敛到 200（上轮 F10） | 代码成立：`RING_LINES = TAIL_LINES = 200`；但 `MODULES.md:289` 仍写「最近 `1024` 行」，回应所称的文档同步未覆盖该文件（非前端，未编入 findings）。 |
| 删除 `WIRE_VERSION`/`URL_FIELD_URL` 与模块级 `allow(dead_code)`（上轮 F9） | 成立，全仓无残留。 |
| 其余 Rust 项（上轮 F1–F7） | 本轮为前端审查，未做运行期复核；`ea13af8`、`6d3c66d` 只改 launcher/client 测试，未见与前端交集。 |

## 结论

前端结构与令牌体系已经收拢，构建、类型检查、单测与 e2e 全部通过；组件、视图、路由名、`format.ts`/`icons.ts`/`api` 的导出都能找到消费者，`package.json` 的 9 个依赖也都有实际使用，没有可直接删除的依赖。

仍有一批确定可删的死代码：旧「最近事件」留下的整条事件链（前端方法、`/api/events`、`Log::events`，现在只剩测试与 e2e 夹具在用）、`useClient()` 的 6 个无消费者返回成员、`AppBar.subtitle`、拓扑页一个死变量，以及若干条不可达的全局/作用域 CSS 规则和 4 个零引用设计令牌。

可证明的缺陷有两条：拓扑页会把「同时作为独立节点与其它路径中间跳」的节点重复放置（P2，浏览器探针复现）；服务页延迟配色被 scoped `.lat` 覆盖，绿/黄/红全部失效（P3，浏览器探针复现，且是上一轮样式去重留下的回归）。另有一条路由兜底越界：未知 `/api/*` GET 会回 200 的 index.html 而不是 404。

## 发现

### [P2][F1] 拓扑页会重复放置「同时是独立节点、又是其它路径中间跳」的节点

**位置** [TopologyView.vue:147](../../frontend/src/views/TopologyView.vue#L147)、[TopologyView.vue:161](../../frontend/src/views/TopologyView.vue#L161)、[TopologyView.vue:189](../../frontend/src/views/TopologyView.vue#L189)、[TopologyView.vue:221](../../frontend/src/views/TopologyView.vue#L221)。

**触发条件** 节点表里一个已勾选节点 X 同时出现在另一节点 B 的 `path` 中，且 B 的路径里 X 的前驱（`owner`）与 X 自己的父节点不同。例：X=`10.0.0.5` 直连（`path=[]`，父为空），B=`10.0.0.6` 的 `path=[hop-y, X]`。这是契约允许的数据形状（`path` 是途经的中间节点，本身也可以是节点表里的一行）。

**实际结果** `link()`（147-155 行）无条件 `parent.set(ip, owner)` 并把 `ip` 追加到新的 `children[owner]`，同一个 IP 因此同时挂在两个父节点下；`place()`（183-203 行）按 `children` 递归，X 以及 X 的子节点各被放置两次。真实 Chrome 探针 `scripts/probe-topology-duplicate.mjs` 用 3 个不同节点（peer-x、peer-b、hop-y）得到 5 个 `g.node`：

```
"nodeGroups": [
  "peer-x | 10.0.0.5 | 12.0 ms",
  "peer-b | 10.0.0.6 | 40.0 ms",
  "hop-y | 10.0.0.7 | 中继",
  "peer-x | 10.0.0.5 | 12.0 ms",
  "peer-b | 10.0.0.6 | 40.0 ms"
]
```

同时 `v-for` 的 `:key` 是节点 IP，重复放置会产生重复 key（Vue 挂载阶段不告警，探针 console 为空）；`edges` 里的 `pos` Map 以 IP 为键（221 行），后写入的副本覆盖先写入的位置，复制节点的连线会指向另一份位置。探针里 3 个节点的图得到 5 条边。

**修法建议** 让每个 IP 只拥有一个父与一个放置位置：`link()` 遇到已有父的 hop 不再改写父节点，改为复用已存在的位置；或在建 `tree` 时先处理已勾选节点、其它路径的 hop 一律复用既有节点位置。补一条不依赖 DOM 的测试：两节点共享一个 hop、且该 hop 本身也是节点时，`placed` 里的 IP 必须唯一。

### [P3][F2] 服务页延迟配色被 scoped `.lat` 覆盖，绿/黄/红全部失效

**位置** [ServicesView.vue:238](../../frontend/src/views/ServicesView.vue#L238)、[base.css:54](../../frontend/src/styles/base.css#L54)。

**触发条件** 打开服务页，任意状态为 `online` 的条目（正常使用路径）。

**实际结果** scoped `.lat` 编译成 `.lat[data-v-…]`，特异度 (0,2,0)，与 base.css 的 `.lat.latency-fast|medium|slow|unknown` 相同；构建产物里 scoped 规则位于 base.css 之后（`dist` CSS 中 `.lat.latency-fast` 偏移 3310，`.lat[data-v-…]` 偏移 12138），后者的 `color:var(--ink-2)` 生效。真实 Chrome 探针 `scripts/probe-services-latency.mjs`（vite dev + `/api` 夹具，同一份组件与样式）：

```
servicesPage.fast: class="lat num latency-fast" -> color rgb(70, 81, 98)   (--ink-2)
servicesPage.slow: class="lat num latency-slow" -> color rgb(70, 81, 98)   (--ink-2)
networkPage.lat:   class="lat num latency-fast" -> color rgb(22, 128, 60)  (--ok，对照)
```

而 ServicesView 自己的注释（237 行）仍写着「<50ms 绿、50–100ms 黄、≥100ms 红、未知灰」。这是上一轮 `5486c6e` 把 `.lat.latency-*` 去重到 base.css 时留下的残余：本页应删掉的重复规则只删到剩一条 `color` 声明，而布局属性 base.css 的 `.lat` 已经提供。

**修法建议** 删除 ServicesView scoped 的 `.lat{color:var(--ink-2)}`（非 online 条目的 `latency-plain` 已由 base.css:58 提供同色），或改用更具体的选择器。回归验证：服务页 `.lat.num` 的计算颜色在 fast/medium/slow/plain 四档分别等于 `--ok`/`--warn`/`--danger`/`--ink-2`，且网络页着色不受影响。

### [P3][F3] 「最近事件」链已无生产消费者：前端方法、`/api/events`、`Log::events` 只剩测试与夹具

**位置** [bridge.ts:67](../../frontend/src/api/bridge.ts#L67)、[router.rs:150](../../crates/panel/src/router.rs#L150)、[router.rs:392](../../crates/panel/src/router.rs#L392)、[log.rs:144](../../crates/engine/src/log.rs#L144)、[fixtures.ts:151](../../frontend/e2e/fixtures.ts#L151)、[tests.rs:394](../../crates/panel/src/tests.rs#L394)。

**触发条件** 静态检查，无运行期触发。

**实际结果** `436e8af` 删掉了数据页右栏的「最近事件」（旧 `DataView.vue` 的 `.events` 区块与 `bridge.events(12)` 调用），但没有删对应接口：`git grep 'bridge\.'` 只列出 snapshot/dashboard/logs/services/settings/reset/update/reconnect，`bridge.events` 无调用者；`/api/events` 只出现在 e2e 夹具与 `crates/panel/src/tests.rs`；`Log::events` 的唯一生产调用是面板 `tail(..., events=true)`。整条链现在只有测试在用，属于「只为测试保留的生产代码」。另外 `bridge.logs(lines?)`/`bridge.events(lines?)` 的 `lines` 参数也没有调用者传值。

**修法建议** 要么删除前端 `bridge.events`、e2e 夹具项、`ApiRoute::Events`/`tail` 的 events 分支、`Log::events` 及对应测试与文案；要么在契约和界面上恢复事件视图。若决定保留待接入，请改注释说明，避免下一轮再被当成死代码。

### [P3][F4] `useClient()` 返回的 6 个成员没有消费者，`status` 计算值完全死代码

**位置** [client.ts:43](../../frontend/src/client.ts#L43)、[client.ts:184](../../frontend/src/client.ts#L184)。

**触发条件** 静态检查。

**实际结果** 返回对象含 `snapshot, nodes, logs, services, banner, status, restarting, refresh, saveSettings, resetConfig, applyUpdate, reconnect, setActionError`。全部 6 个 `useClient()` 调用点只解构 `snapshot`/`nodes`/`logs`/`services`/`banner`/`restarting`/`refresh`（[App.vue:10](../../frontend/src/App.vue#L10)、[DataView.vue:30](../../frontend/src/views/DataView.vue#L30)、[LogsView.vue:5](../../frontend/src/views/LogsView.vue#L5)、[ServicesView.vue:10](../../frontend/src/views/ServicesView.vue#L10)、[SettingsView.vue:7](../../frontend/src/views/SettingsView.vue#L7)、[TopologyView.vue:14](../../frontend/src/views/TopologyView.vue#L14)）；其余 5 个函数在各视图里直接从 `../client` 具名导入。`status` 在定义处之外没有任何读取（`git grep '\bstatus\b' frontend/src` 只命中 return 那一行），`Status` 类型导入也只为它存在。

**修法建议** 删掉 `status` 计算值与 `Status` 导入；返回对象只保留实际被 `useClient()` 消费的 7 项，函数继续用具名导出（`saveSettings`/`resetConfig`/`applyUpdate`/`reconnect`/`setActionError` 已在各视图直接导入）。

### [P3][F5] `AppBar.subtitle` prop 与 `.brand small` 永不渲染

**位置** [AppBar.vue:6](../../frontend/src/components/AppBar.vue#L6)、[AppBar.vue:14](../../frontend/src/components/AppBar.vue#L14)、[AppBar.vue:34](../../frontend/src/components/AppBar.vue#L34)。

**触发条件** 静态检查。

**实际结果** `AppBar` 的唯一使用点是 [App.vue:56](../../frontend/src/App.vue#L56)，未传 `subtitle`；全仓 `git grep 'subtitle='` 为空。因此 `v-if="subtitle"` 的 `<small>` 永不渲染，`.brand small` 规则也永不命中。

**修法建议** 删除 `subtitle` prop、`<small>` 与该 CSS 规则；若确实要显示副标题，在使用点补上并补 e2e 断言。

### [P3][F6] `TopologyView.tree` 里的 `chain` 是死变量，`void chain` 只为压 lint

**位置** [TopologyView.vue:159](../../frontend/src/views/TopologyView.vue#L159)、[TopologyView.vue:169](../../frontend/src/views/TopologyView.vue#L169)。

**实际结果** `const chain = (node.path ?? []).map((hop) => hop.ip);` 之后紧接着 `void chain;`，`chain` 从未被读取；这是 436e8af 重构拓扑图时的残留（循环里直接用 `for (const hop of node.path ?? [])`）。

**修法建议** 删除这两行（变量与 `void` 语句）。

### [P3][F7] base.css 四条选择器在模板中没有对应的 class 组合

**位置** [base.css:72](../../frontend/src/styles/base.css#L72)、[base.css:107](../../frontend/src/styles/base.css#L107)、[base.css:120](../../frontend/src/styles/base.css#L120)、[base.css:125](../../frontend/src/styles/base.css#L125)。

**触发条件** 静态检查（模板 class 与选择器交叉对照）。

**实际结果**

- `.pill.pending .lamp`：`StatusPill` 的 `tone` 只会返回 `""`、`"none"`、`"half"`（[StatusPill.vue:20-25](../../frontend/src/components/StatusPill.vue#L20)），`pending` 状态由 base.css:65 的 `.lamp.pending` 着色，`.pill` 上永远不会出现 `pending`。
- `.notice.warn`：全仓 notice 只使用 `error`、`info`、`strip`（[App.vue:71](../../frontend/src/App.vue#L71)、[DataView.vue:346-349](../../frontend/src/views/DataView.vue#L346)、[ServicesView.vue:161](../../frontend/src/views/ServicesView.vue#L161)、[SettingsView.vue:233](../../frontend/src/views/SettingsView.vue#L233)）。
- `.kv dd.danger`：`git grep '<dd'` 中没有任何 `danger` class；错误值走 `.warn` 或外层 `.err`。
- `.section>header .end`：没有任何 `section>header` 内出现 `.end`（`.end` 只出现在 AppBar、DataView 的 notice/row、ServicesView 的 row）。

**修法建议** 按上表删除四条规则；如果未来要用，等模板真的产出该组合时再加。

### [P3][F8] 两处 scoped 死规则与一对重复定义

**位置** [DataView.vue:553](../../frontend/src/views/DataView.vue#L553)、[SettingsView.vue:319](../../frontend/src/views/SettingsView.vue#L319)、[SettingsView.vue:321](../../frontend/src/views/SettingsView.vue#L321)、[SettingsView.vue:324](../../frontend/src/views/SettingsView.vue#L324)。

**实际结果**

- `.plane.quiet`（DataView）：模板里的 `.plane` 只有 `<span class="plane" …>`（373、375 行），没有 `quiet`。
- `.state.full>header .lamp`（SettingsView）：`:class="phase"` 的 `Phase` 联合类型（39 行）不含 `full`，永不命中。
- `.state.connecting>header .lamp` 与私有 `@keyframes pulse`（321、324 行）：`stateLamp` 在 `connecting` 时已返回 `"pending"`（111 行），base.css:65-66 的 `.lamp.pending` 已给出同样的 accent 背景与 pulse 动画；这两条是等价重复（scoped keyframes 还会另生成一份名字）。

**修法建议** 删除 `.plane.quiet`、`.state.full`；连接中只需 base 的 `.lamp.pending`，删掉 scoped 的 `.state.connecting` 规则与 `@keyframes pulse`。

### [P3][F9] 设置页模板里两个 class 没有任何 CSS 规则

**位置** [SettingsView.vue:219](../../frontend/src/views/SettingsView.vue#L219)、[SettingsView.vue:228](../../frontend/src/views/SettingsView.vue#L228)。

**实际结果** `<div class="view scroll">` 的 `scroll` 只在 [DataView.vue:533](../../frontend/src/views/DataView.vue#L533) 的 scoped 样式里定义，scoped 不会跨组件生效；SettingsView 的 `.view` 自己已有 `overflow-y:auto;scrollbar-gutter:stable`（314 行）。`state-title` 全仓没有选择器（`git grep '\.state-title'` 为空），只是无意义 token。

**修法建议** 删掉这两个 class；若希望 `.scroll` 成为跨页原语，按上一轮 `.dot-sep` 的做法移入 base.css 并统一使用。

### [P3][F10] tokens.css 有 4 个令牌在客户端仓库内零引用

**位置** [tokens.css:58](../../frontend/src/styles/tokens.css#L58)、[tokens.css:60](../../frontend/src/styles/tokens.css#L60)、[tokens.css:64](../../frontend/src/styles/tokens.css#L64)、[tokens.css:65](../../frontend/src/styles/tokens.css#L65)。

**实际结果** 对 `frontend/src` 22 个文件做 `var(--name)` 精确计数：`--appbar`、`--sidebar`、`--tabbar`、`--touch` 均为 0（同前缀的 `--appbar-desktop` 只用 1 次）。注释称「客户端面板与服务端控制台用同一套名字与同一套取值」，但这几个是服务端侧栏/窄屏底栏/触控尺寸，客户端面板是桌面单栏布局，没有消费者；`--appbar` 也已被 `--appbar-desktop` 取代。

**修法建议** 删除这四个令牌；如果跨端共用是明确目标，在注释里标明「服务端保留、客户端不用」，等控制台对齐时再统一处理，避免读者以为本仓库有消费者。

### [P3][F11] 未知 `/api/*` GET 会落到 SPA 兜底并回 200 HTML

**位置** [router.rs:263](../../crates/panel/src/router.rs#L263)、[router.rs:287](../../crates/panel/src/router.rs#L287)、[assets.rs:14](../../crates/panel/src/assets.rs#L14)、[assets.rs:30](../../crates/panel/src/assets.rs#L30)。

**触发条件** 请求一个不存在的接口路径，例如 `GET /api/no-such`。

**实际结果** `ApiRoute::from_path` 返回 `None` 后没有按 `/api/` 前缀拒绝：方法检查通过，`assets::is_asset("/api/no-such")` 为假，`assets::serve` 走 `or_else(index.html)`，最终返回 `200 text/html` 的首页；token guard 与 404 都不发生。`bridge.call` 会对这份 HTML 调 `res.json()` 抛 `SyntaxError`，前端显示「后端调用失败：Unexpected token '<'…」，与真实原因无关；脚本或代理也无法区分「接口不存在」与「页面路由」。

**修法建议** 在 SPA 兜底前把 `/api/` 前缀单独判掉，返回 404 JSON；补一条路由测试（`GET /api/no-such` 期望 404）。`assets::serve` 的 `None → 404` 分支与 MIME 表的其余扩展名目前也不可达（见待确认）。

### [P3][F12] 面板/前端注释与当前实现不符，其中一条会误导安全评审

**位置** [vite.config.ts:4](../../frontend/vite.config.ts#L4)、[assets.rs:3](../../crates/panel/src/assets.rs#L3)、[router.rs:127](../../crates/panel/src/router.rs#L127)、[http.rs:4](../../crates/panel/src/http.rs#L4)、[guard.rs:4](../../crates/panel/src/guard.rs#L4)。

**实际结果**

- `vite.config.ts` 说 `frontend/dist` 由「构建脚本复制进 internal/uits/page，用 go:embed 打进二进制（见 internal/uits/statics.go）」：仓库已无 Go 面板，实际是 `crates/panel/src/assets.rs:10` 的 `include_dir!` 直接嵌入。
- `assets.rs` 的路径链写作「crates/panel -> client-rust -> 仓库根」，`client-rust` 已不存在。
- `router.rs:127` 让读者「见 README 的「面板路由」」，`README.md` 没有该表（`git grep 面板路由` 为空）。
- `http.rs:4-5` 说「4 个线程足够覆盖浏览器 2 秒一次的轮询」，前端 `POLL_MS = 1000`（client.ts:16），契约也是 1 s。
- `guard.rs:4-6` 说「校验 Host…就够了，不需要令牌」，但 `bearer_allowed`（guard.rs:43）是 `/api` 的唯一身份判据，`Router.handle` 在 guard 之后强制 401（router.rs:275-279）。安全评审读注释会得出相反结论。

**修法建议** 按当前实现改注释；`guard.rs` 的模块说明应与令牌校验合并成一段，明确「Host/同源挡浏览器跨站，Bearer 令牌是 API 身份」。

### [P3][F13] 148c7af 改了面板路由，根仓库契约里的路径仍是旧的

**位置** [client.md:110](../../../docs/contract/client.md#L110)、[client.md:112-117](../../../docs/contract/client.md#L112)。

**触发条件** 对照阅读契约与 `frontend/src/router.ts`。

**实际结果** 契约仍写「未知路径与 `/` 改写为 `/network`」，表格里是 `/network`、`/service`、`/log`、`/config`；代码已是 `/admin/network`、`/admin/service`、`/admin/log`、`/admin/config`（router.ts:26-33），托盘入口是 `/admin/?token=…`（crates/panel/src/lib.rs:71）。契约是线上行为与面板路由的唯一出处（AGENTS「契约先改文档」），148c7af 只改了客户端仓库。

**修法建议** 在根仓库更新该章节的路径与托盘入口说明；本轮只读根仓库，未改动。

## 待确认

1. 拓扑页的默认全选只在第一次拿到节点时落一次（[TopologyView.vue:39-47](../../frontend/src/views/TopologyView.vue#L39) 的 `seeded`），之后新加入 mesh 的节点不会自动出现在图上，计数却显示「已选 n / m」。是保留用户手动取消还是始终默认全选，属产品意图，本轮未计入 findings。
2. API 类型镜像字段没有前端读取者：`Snapshot.corePathUsed`、`Snapshot.corePid`、`Snapshot.updateNotes`、`NodeRow.proxyCidrs`（`git grep` 无读取）。`types.ts:1` 声明与 Rust 侧 JSON 一一对应，按契约镜像保留，未计死代码。
3. `assets.rs` 的 MIME 表含 `htm/mjs/json/ico/png/woff2` 六个当前嵌入产物不会出现的扩展名；`serve` 的 `None → 404` 分支也实际不可达（vite 必产 index.html；`include_dir!` 只证目录存在）。判定为防御性代码，未计。
4. `frontend/tsconfig.json` 的 `include` 只覆盖 `src/**`，`pnpm typecheck` 不检查 `frontend/e2e/*.ts`、`vite.config.ts`、`playwright.config.ts`；这些文件的类型错误只会在运行时暴露。
5. e2e 未覆盖托盘的实入口 `/admin/?token=…`；尾斜杠匹配依赖 vue-router 的 `strict:false` 默认值（已从 `node_modules/vue-router/dist/vue-router.js` 的 `BASE_PATH_PARSER_OPTIONS` 与 `pattern += "/?"` 确认），但未在浏览器里实测该 URL。
6. F1 的触发面按契约数据形状构造（`path` 中间跳同时是节点行）；未接真实 core 的路由表确认这种形状在实际 mesh 中出现的频率。
7. `frontend/src/assets/` 是本地空目录（git 不跟踪，是 184d77 删除 `src/assets/icon.svg` 后 checkout 的残留），不属于仓库内容。

## 构建与测试

均在本机 Windows 执行，pnpm 用 `C:\Users\me\AppData\Roaming\npm\pnpm.cmd`；构建前工作区干净，构建只生成被 gitignore 的 `frontend/dist`。

| 命令 | 结果 |
| --- | --- |
| `pnpm typecheck`（`frontend/`） | 通过，exit 0。 |
| `pnpm test` | 19 passed（1 个测试文件），exit 0。 |
| `pnpm build` | 通过：`dist/index.html` 0.45 kB、`assets/index-B7Btp9Eb.css` 29.06 kB、`assets/index-Z1kLmf49.js` 141.14 kB（gzip 53.34 kB）。 |
| `pnpm test:e2e` | 10 passed（4 workers，27.4 s）。 |
| `cargo test -p mesh-panel --lib --locked --offline` | 45 passed，0 failed（2.29 s）；在重建 `frontend/dist` 之后执行，覆盖 SPA 兜底与 `/admin*` 页面路径。 |
| `node scripts/probe-services-latency.mjs` | 复现 F2（服务页 fast/slow 均为 `rgb(70, 81, 98)`，网络页对照为 `rgb(22, 128, 60)`）。 |
| `node scripts/probe-topology-duplicate.mjs` | 复现 F1（3 个节点渲染成 5 个 `g.node`）。 |

`scripts/` 说明：两个探针都自起 `vite dev`（端口 9245，需空闲）并在退出时 `taskkill`；`/api/**` 用 Playwright `page.route` 就地应答，不依赖真实客户端与 `.mock/mock-client`。运行方式：`node code-reviews/2026-12-04T18-25-57+0800_148c7a/scripts/<name>.mjs`。

## 未验证项

- 未启动真实客户端（Windows 托盘/UAC、Linux headless）；浏览器探针只验证构建产物/dev 服务器 + mock API，托盘的 `/admin/?token=` 与第二次启动读 `config/ui.json` 唤起未实测。
- 未核验 1100/890 断点下的真实窗口布局与滚动区（只静态读 CSS）；未做视觉回归截图。
- 未接真实 core/控制面的节点、路由与服务清单数据；F1 的触发面按契约形状构造。
- Rust 引擎与启动器（含 `bca46ca`、`ea13af8`、`6d3c66d` 及上一轮 F1–F7）不在本轮复核范围。
- F3/F11 为静态可证，未在真实面板服务上请求 `/api/events` 或未知 `/api/*`。
- 服务端控制台与 `tokens.css` 的跨端对齐未核（跨仓）。
- 未运行安全/网络探测，未打包、未发布、未提交。

## 工作区

本轮唯一改动是新增本审查目录（`REVIEW.md` 与 `scripts/` 两个探针），`git status --short` 只有：

```
?? code-reviews/2026-12-04T18-25-57+0800_148c7a/
```

未修改任何生产/测试代码，未 commit、未 push。
