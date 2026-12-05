# 客户端前端审查修复回应

- 对应审查：[REVIEW.md](REVIEW.md)（被审提交 `148c7af`，分支 `main`）。
- 响应时间：`2026-12-04T18:56:21+08:00`（Asia/Shanghai）。
- 工作方式：逐条按审查记录修复；按主线要求不 `git commit`、不 `git push`，改动全部留在工作区（清单见文末）。

## 逐条响应

| 编号 | 结论 | 位置与做法 | 验证 |
| --- | --- | --- | --- |
| F1 | 已修 | 把拓扑排布抽成纯函数：新增 `frontend/src/topology.ts`（`buildTopology()` 与画布常量），`TopologyView.vue` 的 `tree` 改为 `computed(() => buildTopology(pickedList.value))`。算法改为两段：先登记节点表里的全部勾选节点，再逐个按自己的 `path` 落位；`link()` 遇到已有父的 IP 直接复用既有位置，不改写父、不重复挂 children；其它路径里的 hop 若是已登记节点则跳过 link、只借位置。每个 IP 因此只有一个父与一个放置位置，`v-for` 无重复 key。 | 新增 `frontend/src/topology.test.ts`（不依赖 DOM）：X 既是独立节点、又是 B 路径的中间跳时，`placed` 的 IP 唯一，`parent(X)` 为空、`parent(B)=X`，补链路的中间跳仍以 `hop=true` 占位入图。`pnpm test` 20 passed；e2e 10 passed（勾选/默认全选与 hop 占位渲染逻辑未改，仅搬迁纯计算）。 |
| F2 | 已修 | `ServicesView.vue` 删除 scoped `.lat{color:var(--ink-2)}` 及其上只解释颜色的注释；延迟配色回到 `base.css` 的 `.lat.latency-*`（`latency-plain` 供非 online 条目）。 | 构建后检查 `dist` CSS：ServicesView 的 `.lat` 规则已不存在，仅剩 base 的四档配色；e2e 服务页通过。未做浏览器取色探针（e2e 只断言骨架）。 |
| F3 | 已修 | 动手前 `git grep` 确认无生产消费者（`bridge.events` 无调用点；`/api/events` 只出现在 e2e 夹具与 panel 测试；`Log::events` 唯一调用是 panel 的 `tail(..., events=true)`）。删除：`bridge.events` 与 `bridge.logs` 的 `lines` 参数（无调用者传值）；e2e 夹具 `/api/events` 项；panel 的 `ApiRoute::Events`/`from_path`/`methods`/`dispatch` 分支及 `tail` 的 `events` 参数；engine 的 `Log::events`、`noise()`、`events_skip_noise_and_keep_app_lines` 用例与「最近事件」注释；panel 测试里的 events 断言。`crates/text/lang` 无对应 events 文案 id（grep 无命中），无需删除。 | `cargo test --workspace` 全通过；`/api/events`、`bridge.events`、`Log::events` 全仓无残留。 |
| F4 | 已修 | `client.ts` 删除 `status` 计算值与 `Status` 类型导入；`useClient()` 只返回实际被解构的 `snapshot/nodes/logs/services/banner/restarting/refresh`；`saveSettings/resetConfig/applyUpdate/reconnect/setActionError` 仍为具名导出（各视图直接导入）。 | 6 个 `useClient()` 调用点全部覆盖；`pnpm typecheck`、`pnpm build` 通过。 |
| F5 | 已修 | `AppBar.vue` 删除 `subtitle` prop、模板里的 `<small>` 与 `.brand small` 规则。 | typecheck、e2e（顶栏四个标签渲染）通过。 |
| F6 | 已修 | 随 F1 抽取，`chain` 变量与 `void chain` 已从 `TopologyView.vue` 消失（视图不再有排布计算）。 | 同 F1。 |
| F7 | 已修 | `base.css` 删除 `.pill.pending .lamp`、`.section>header .end`、`.kv dd.danger`；按主线要求保留 `.notice.warn`（服务端将改用它）与 `.kv dd.warn`。未删其它规则。 | 与 server 侧镜像逐字核对：server 已被另一端同步删除同样三条，两侧正文一致（服务端仅在文件头补了「实际消费子集」注释）。 |
| F8 | 已修 | `DataView.vue` 删 `.plane.quiet`；`SettingsView.vue` 删 `.state.full`、`.state.connecting` 与私有 `@keyframes pulse`。连接中由 base 的 `.lamp.pending` 提供同款 accent 背景与呼吸动画（`stateLamp` 在 connecting 时已返回 `pending`）。 | typecheck/build 通过；e2e 设置页通过。 |
| F9 | 已修 | `SettingsView.vue` 模板 `.view scroll` → `.view`；`state-title` class 去掉（`<span>连接</span>` 保留文本）。 | typecheck、e2e 设置页通过。 |
| F10 | 已修 | `tokens.css` 删除 `--appbar`、`--sidebar`、`--tabbar`、`--touch`；按要求保留 `--rail`、`--rail-tight`。 | 全仓 `var()` 计数为 0；与 server 镜像核对一致（server 已同步删同样四个）。 |
| F11 | 已修 | `router.rs` 在 `ApiRoute::from_path` 未命中后、SPA 兜底之前，对 `path.starts_with("/api/")` 返回 `Response::error(404, "not_found")`，形状与其它错误响应一致（JSON、`application/json; charset=utf-8`）。补测试 `unknown_api_paths_are_404_json_not_the_spa`（`GET /api/no-such` → 404 + JSON + `error=not_found`）。 | `cargo test -p mesh-panel --lib` 46 passed。 |
| F12 | 已修 | 五处按实现改写：`vite.config.ts`（dist 由 `crates/panel/src/assets.rs` 的 `include_dir!` 编译期嵌入）；`assets.rs` 路径链改为「crates/panel 上跳两级到客户端仓库根，直接吃 frontend/dist」；`router.rs` 去掉不存在的「README 面板路由」表引用并改为按 `from_path`/`dispatch`/`methods` 说明（路由数同时由十改九，F3 删除 events 后）；`http.rs` 轮询间隔改为 1 秒（前端 `POLL_MS=1000`）；`guard.rs` 模块说明拆成「Host/同源挡浏览器」与「Bearer 令牌是 /api 身份」两段。 | `cargo fmt --check` 通过；测试通过；typecheck 通过。 |
| F13 | 未修 | 属根仓库 `docs/contract/client.md` 的面板路径过期（`/network` 等未加 `/admin` 前缀，托盘入口说明未更新）。文档改动未获授权，且根仓库无 remote；按要求不动根仓库，需单独授权后更新。 | — |

## 构建与测试

均在本机 Windows 执行；pnpm 用 `C:\Users\me\AppData\Roaming\npm\pnpm.cmd`，cargo 用 `C:\Users\me\.cargo\bin`。

| 命令 | 结果 |
| --- | --- |
| `pnpm typecheck`（`frontend/`） | 通过，exit 0。 |
| `pnpm test` | **20 passed**（2 个文件：`format.test.ts` 19 + `topology.test.ts` 1；原 19，新增 1 条拓扑单测）。 |
| `pnpm build` | 通过，65 modules；`dist/index.html` 0.45 kB、CSS 28.40 kB（原 29.06）、JS 141.01 kB（原 141.14）。 |
| `pnpm test:e2e` | **10 passed**（4 workers，40.3 s）。 |
| `cargo test --workspace` | 全通过，0 failed。`mesh-panel` **46 passed**（原 45，新增 1 条路由用例；events 断言并入原 logs 用例，未减少用例数）；`mesh-engine` 181 passed（删除 events 用例 1 条，原 182）。 |
| `cargo test -p mesh-panel --lib` | 46 passed，0 failed（`router.rs` 改动后复跑）。 |
| `cargo fmt --check` | 首次因 F3 删除枚举分支后的 `methods()` 换行报 diff；`cargo fmt` 后复跑通过，随后重跑上述 cargo 测试通过。 |

## 未自动验证项

- F2 只静态确认 ServicesView 的 `.lat` 规则从构建产物消失，未用浏览器探针读取 fast/medium/slow/plain 四档计算颜色（e2e 只断言页面骨架，不断言颜色）。
- F1 的触发面仍按契约数据形状构造（`path` 中间跳同时是节点行），未接真实 core 路由表确认该形状出现频率；单测覆盖去重与父节点归属，未在真实浏览器里复查拓扑图渲染（拓扑页不在现有 e2e 覆盖范围内）。
- 未做 1100/890 断点下的视觉回归截图；未启动真实客户端核托盘的 `/admin/?token=` 入口（本轮未改该链路）。
- F13 未改根仓库文档，待授权。

## 未提交改动

工作区未 commit、未 push。改动文件：

```
 M crates/engine/src/log.rs
 M crates/panel/src/assets.rs
 M crates/panel/src/guard.rs
 M crates/panel/src/http.rs
 M crates/panel/src/router.rs
 M crates/panel/src/tests.rs
 M frontend/e2e/fixtures.ts
 M frontend/src/api/bridge.ts
 M frontend/src/client.ts
 M frontend/src/components/AppBar.vue
 M frontend/src/styles/base.css
 M frontend/src/styles/tokens.css
 M frontend/src/views/DataView.vue
 M frontend/src/views/ServicesView.vue
 M frontend/src/views/SettingsView.vue
 M frontend/src/views/TopologyView.vue
 M frontend/vite.config.ts
?? frontend/src/topology.ts
?? frontend/src/topology.test.ts
?? code-reviews/2026-12-04T18-25-57+0800_148c7a/RESPONSE.md
```

说明：`frontend/src/styles/base.css`、`tokens.css` 是双端镜像文件；本次只在客户端仓库删改，server 仓库对应文件已由服务端修复者同步为同样的内容（除文件头注释），未在本仓库外动手。
