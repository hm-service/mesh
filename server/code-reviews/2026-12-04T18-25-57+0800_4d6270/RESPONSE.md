# 控制台前端交叉审查修复记录

| 项目 | 内容 |
| --- | --- |
| 响应时间 | 2026-12-04T18:58:43+08:00（Asia/Shanghai） |
| 被审提交 | `4d627009119416e92d4b981e693780074a2ed274` |
| 分支 | `newui` |
| 审查记录 | [REVIEW.md](REVIEW.md)（F1–F15） |
| 修复方式 | 按主线给定的修复决策逐条执行，未扩大范围；未 `git commit`、未 `git push`，改动留在工作区 |
| 工作区 | 干净开始，结束时仅本文档所在目录与下列源码改动未提交 |

## 逐条响应

| 编号 | 结论 | 位置 | 做法 | 验证 |
| --- | --- | --- | --- | --- |
| F1 | 已修 | [App.vue:141](../../frontend/src/App.vue#L141)、[:259](../../frontend/src/App.vue#L259)、[UpdatesView.vue:89](../../frontend/src/components/UpdatesView.vue#L89)、[:240](../../frontend/src/components/UpdatesView.vue#L240) | 保留 `loadReleases`，新增 `refreshReleases`；`watch(page)` 在进入设置页（route name = `config`）时重取一次，失败仍走既有 `loadReleases` 错误处理。更新页在 `releases === null` 时显示提示条与「重试」（事件回 App）。发布状态从 `null` 变为有值时按服务端内容重建草稿，重试成功后表单不再为空。 | typecheck、build 通过；代码路径静态核对；未注入网络故障复现 |
| F2 | 已修 | [NewDeviceDialog.vue:38](../../frontend/src/components/NewDeviceDialog.vue#L38)、[:43](../../frontend/src/components/NewDeviceDialog.vue#L43)、[:68](../../frontend/src/components/NewDeviceDialog.vue#L68)、[:181](../../frontend/src/components/NewDeviceDialog.vue#L181) | 遮罩回调与捕获阶段 Esc 在 `busy` 时直接 return；取消按钮 `:disabled="busy"`。成功后的 `locked` 面板（此时 `busy` 已为 false）允许关闭。 | typecheck 通过；静态核对三条关闭路径 |
| F3 | 已修 | [LogsView.vue:35](../../frontend/src/components/LogsView.vue#L35)、[:42](../../frontend/src/components/LogsView.vue#L42) | 复用 `src/sequence.ts` 的 `Sequence`：每次请求先领号，响应（含错误）在代次过期时丢弃，只让最新一次落地；手动刷新照常立即发请求，不再被更早的慢响应覆盖。 | typecheck、test 通过 |
| F4 | 保留 | [base.css:1](../../frontend/src/styles/base.css#L1) | 按决策不删规则；文件头注释补出服务端实际消费的子集（`.page`、`.metrics`、`.lamp`、`.tag`、`.segmented`、`.section`、`.empty`、`.btn`、`.num/.tnum`），其余为客户端专用，逐字一致的约定仍有效。 | — |
| F5 | 已修 | [style.css:8](../../frontend/src/style.css#L8)、[:279](../../frontend/src/style.css#L279)、[:795](../../frontend/src/style.css#L795) | 删 `style.css` 与 `base.css` 逐字重复的 `*`、`html,body,#app`、`body`、`.page-head/.page-title/.page-sub/.page-actions`、`button` 的 `font-family`（只留 `html` 上 base 没有的 `overflow` 与点击高亮）。`.notice` 收敛：删旧块，模板改用 `class="notice warn"`，`style.css` 只保留与 base 不冲突的间距覆盖与子元素规则；配色/边框/圆角全部来自 `.notice.warn`。 | 构建产物 CSS 断言 `.notice`、`.notice.warn`、`.notice svg` 存在；无头 Chrome 用构建产物 CSS + 设备页同结构 fixture 截图确认提示条仍有可见样式（临时文件已删） |
| F6 | 已修 | [style.css:691](../../frontend/src/style.css#L691)、[:746](../../frontend/src/style.css#L746)、[:787](../../frontend/src/style.css#L787) | 删除 `.edit-form`、`.key-value`、`.callout.warn` 三条无引用规则。 | 全仓 grep 命中 0；构建产物 CSS 断言三者不存在 |
| F7 | 保留 + 同步 | [tokens.css:1](../../frontend/src/styles/tokens.css#L1) | 按决策保留客户端镜像令牌；文件头注释补出服务端消费的子集，其余（`--rail`、`--rail-tight`）注明客户端专用。按客户端侧本轮删改同步删除 `--appbar`、`--sidebar`、`--tabbar`、`--touch` 四个令牌。 | `audit-css.mjs`：未引用令牌只剩 `--rail`、`--rail-tight`，均在注释声明的客户端专用集合内 |
| F8 | 已修 | [api.ts:287](../../frontend/src/api.ts#L287) | 删除全仓无调用的 `api.setDeviceGroup`；后端 `PUT /api/admin/devices/{id}/group` 路由保留并由 F15 的鉴权遍历覆盖。 | 全仓 grep 命中 0；typecheck 通过 |
| F9 | 已修 | [router.ts:10](../../frontend/src/router.ts#L10) | 删除三个视图 import 与路由记录的 `component`；无视图记录用类型合法的 `children: []` 表达并在注释说明「路由只负责地址 → 路由名，视图由 App 渲染」。同步 `App.vue:23` 的注释。未改成 RouterView。 | typecheck、build 通过；路由跳转由 test/build 与静态核对覆盖 |
| F10 | 已修 | [ConfirmDialog.vue:5](../../frontend/src/components/ConfirmDialog.vue#L5)、[api.ts:159](../../frontend/src/api.ts#L159)、[NewDeviceDialog.vue:14](../../frontend/src/components/NewDeviceDialog.vue#L14)、[logformat.ts:2](../../frontend/src/logformat.ts#L2)、[logformat.test.ts:14](../../frontend/src/logformat.test.ts#L14) | 删 `ConfirmDialog.disabled` prop（`disabled` 只保留 `busy`）；删 `ApiError.code` 字段（构造参数 `code` 仍用于生成文案）；`created` 改为无参 emit，父级 `onCreated()` 本就无参；删 `LogEntry.parsed`，测试改为断言可观察结果（`time`/`level`/`text` 与解析失败时原文透传）。 | typecheck、test（55 通过）覆盖 |
| F11 | 已修 | [DevicesView.vue:653](../../frontend/src/components/DevicesView.vue#L653)、[DeviceRow.vue:90](../../frontend/src/components/DeviceRow.vue#L90)、[:93](../../frontend/src/components/DeviceRow.vue#L93)、[DeviceGroupHead.vue:73](../../frontend/src/components/DeviceGroupHead.vue#L73)、[format.ts:47](../../frontend/src/format.ts#L47) | 选择删除 `is-dragging`/`is-sorting` 绑定（拖拽差异已由 Sortable 的 ghost/chosen/drop-target 与 rows-empty 的 active 承担，不再补新规则）；删 `live-text` 与 `cell cfg`；`lamp idle` 统一为默认 `lamp`（format.ts 两处返回、DeviceGroupHead、format.test 两处断言）。 | 全仓 grep 命中 0；`audit-css.mjs` 无新增无规则 class；typecheck、test 通过 |
| F12 | 已修 | [pages.go:58](../../api/pages.go#L58) | 只对 `assets/` 前缀给 `public, max-age=31536000, immutable`，其余嵌入文件（当前只有 `favicon.svg`）给 `no-cache`；`index.html` 仍走入口文档的 `no-store`。回归用例新增 `/admin/favicon.svg` → 200 + `no-cache`。 | `go test ./api/...` 通过 |
| F13 | 已修（a 部分约束） | [ConfirmDialog.vue:35](../../frontend/src/components/ConfirmDialog.vue#L35)、[ConfigEditDialog.vue:106](../../frontend/src/components/ConfigEditDialog.vue#L106)、[NewDeviceDialog.vue:128](../../frontend/src/components/NewDeviceDialog.vue#L128)、[App.vue:292](../../frontend/src/App.vue#L292)、[DeviceGroupHead.vue:62](../../frontend/src/components/DeviceGroupHead.vue#L62) | a) 三个对话框补 `aria-labelledby` + 标题 id，打开时移动初始焦点（确认框落在「取消」，避免回车直接执行危险动作）；b) 顶栏 tab 与抽屉按钮补 `aria-current="page"`；c) 分组头把「分组名 + 统计 + 折叠箭头」包成真正的 `button.group-toggle[aria-expanded]`，改名/删除移出该按钮；箭头用绝对定位保持在行尾，行布局与键盘行为不变（Tab 到按钮、Enter/Space 切换）。**Tab 焦点约束未做**（代价过大，本轮不做，见未做项）。 | typecheck 通过；无头 Chrome fixture 截图确认分组头布局与折叠箭头位置不变；未做读屏实测 |
| F14 | 已修（最小方案） | [SettingsView.vue:61](../../frontend/src/components/SettingsView.vue#L61)、[App.vue:181](../../frontend/src/App.vue#L181)、[:391](../../frontend/src/App.vue#L391) | SettingsView 用 `defineExpose({ hasDraft })` 暴露「模板或服务定义有未保存草稿」；App 在 `go()` 切走设置页且脏时用 `ConfirmDialog` 拦截，确认后跳转、取消留在原页。**限制**：浏览器前进/后退与手改地址不经过 `go()`，不弹确认（未拦截，本轮最小修法范围外）。 | typecheck 通过；静态核对两条 URL 切换路径 |
| F15 | 已修 | [api.go:154](../../api/api.go#L154)、[:182](../../api/api.go#L182)、[:215](../../api/api.go#L215)、[regress_test.go:72](../../api/regress_test.go#L72) | 把 22 条 `/api/admin` 路由收敛为 `managementRoutes` 注册表，由 `s.admin` 统一注册；导出 `api.AdminRoutes()` 供测试遍历。`TestManagementRoutesRequireSession` 清单补全到 22 条，并新增防漏检断言：清单长度与注册表一致、且每条都在注册表里（按 `{id}`/`{platform...}` 展开后比对）。 | `go test ./...` 通过；子用例 13 → 22 |

### 共享文件同步（F4/F7 例外）

按决策同步客户端侧本轮删改，只在服务端镜像文件里动这些：

- `base.css`：删 `.pill.pending .lamp`、`.kv dd.danger`、`.section>header .end`。其中 `.section>header .end` 服务端设置页/更新页仍在用，形状原样挪到 `style.css`（[:795](../../frontend/src/style.css#L795)），渲染不变。
- `tokens.css`：删 `--appbar`、`--sidebar`、`--tabbar`、`--touch`；其余令牌未动。

## 构建与测试结果

| 项目 | 命令 | 结果 |
| --- | --- | --- |
| 类型检查 | `pnpm typecheck`（`vue-tsc --noEmit`） | 退出码 0，无输出 |
| 前端单测 | `pnpm test`（vitest run） | 4 个文件、**55 个用例全过**；用例数 55 → 55（logformat 6、format 11 的断言按 F10/F11 改写，未增减用例） |
| 前端构建 | `pnpm build` | 成功：66 个模块，CSS 33.64 kB、JS 207.85 kB |
| Go 格式 | `gofmt -l .` | 输出为空 |
| Go 静态检查 | `go vet ./...` | 无输出（通过） |
| Go 构建 | `go build ./...` | 通过 |
| Go 测试 | `go test ./... -count=1` | 11 个有测试的包全 ok，4 个包无测试文件（`internal/fakecli`、`internal/testenv`、`tools/schemadump`、`tools/signpkg`）；`TestManagementRoutesRequireSession` 子用例 13 → 22，缓存测试新增 `favicon.svg` 断言 1 条 |
| 样式探针 | `node code-reviews/2026-12-04T18-25-57+0800_4d6270/scripts/audit-css.mjs frontend` | 368 条规则、候选未用 23 条，全部是 `base.css` 里按 F4 保留的客户端专用规则；49 个令牌、未引用 2 个（`--rail`、`--rail-tight`，按 F7 保留并在注释注明） |
| 样式重复探针 | `node .../audit-duplicate-css.mjs` | 剩余 4 处同名选择器均为「不同声明」的局部覆盖：`html`（base 高度 / 本文件 overflow 与点击高亮）、`.page`（base 骨架 / 本文件 max-width）、`button`（base 字体 / 本文件形状）、`.notice`（base 配色 / 本文件间距与子元素）；无逐字重复、无冲突语义 |

## 未自动验证项

- 未启动浏览器做「登录后」的 E2E：路由直达/刷新/前进后退、拖拽落点与自动滚动、窄屏抽屉、Escape 分层关闭、日志跟随滚动仍只有静态依据（与上轮相同）。
- F13 未做读屏或键盘实测；三个对话框的 **Tab 焦点约束未实现**（本轮只补可访问名称与初始焦点）。
- F14 的浏览器前进/后退、手改地址不弹确认（见上表限制）。
- F1 未注入网络故障实际复现「失败 → 重试 → 恢复」，只有代码路径与构建产物验证。
- 未在真实 embed 产物（`go embed` 后的二进制）上做浏览器验证；`go test` 使用本地 `frontend/dist`（已重新构建）。
- 无头 Chrome 只用于核对提示条与分组头的静态 fixture 布局，不是完整页面回归。

## 改动文件清单

Go（3）：

- [api/api.go](../../api/api.go)（管理面路由注册表 + 导出 `AdminRoutes`）
- [api/pages.go](../../api/pages.go)（静态缓存策略）
- [api/regress_test.go](../../api/regress_test.go)（22 条路由清单 + 注册表对照；favicon 缓存用例）

前端（19）：

- [App.vue](../../frontend/src/App.vue)、[router.ts](../../frontend/src/router.ts)、[api.ts](../../frontend/src/api.ts)、[format.ts](../../frontend/src/format.ts)、[format.test.ts](../../frontend/src/format.test.ts)、[logformat.ts](../../frontend/src/logformat.ts)、[logformat.test.ts](../../frontend/src/logformat.test.ts)
- 组件：`DeviceGroupHead.vue`、`DeviceRow.vue`、`DevicesView.vue`、`LogsView.vue`、`ConfigEditDialog.vue`、`ConfirmDialog.vue`、`NewDeviceDialog.vue`、`SettingsView.vue`、`UpdatesView.vue`
- 样式：`style.css`、`styles/base.css`、`styles/tokens.css`

未提交、未推送。
