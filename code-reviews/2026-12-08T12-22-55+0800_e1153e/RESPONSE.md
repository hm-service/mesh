# 审查响应（修复记录）

| 项目 | 内容 |
| --- | --- |
| 对应审查 | [REVIEW.md](REVIEW.md)（`code-reviews/2026-12-08T12-22-55+0800_e1153e/`） |
| 被审提交 | `e1153e019a69af47e692a315f67f9cf2ab690221` |
| 响应时间 | 2026-12-08T12:44:08+08:00（Asia/Shanghai，UTC+8） |
| 处置结果 | F1–F15 全部修复（15/15），无拒绝项 |
| 结论 | 审查未发现 P0/P1/P2；本轮修复集中在注释准确性、死代码与重复实现，附带 1 条回归 e2e |

## 逐条响应

| 编号 | 结论 | 位置 | 做法与验证 |
| --- | --- | --- | --- |
| F1 侧栏节点摘要依赖首帧时序 | 已修 | `client/frontend/src/client.ts`、`components/NavRail.vue` | `fetchOnce` 改为「网络页或节点表尚为 null 时取 dashboard」：首刷无论停在哪个板块都拿到节点表，不再依赖 `router` 尚未就绪的巧合；`NavRail` 的注释按实现重写。新增 e2e「深链接打开非网络页，侧栏仍拿到节点数据」（断言出现「2 台在线」且没有「节点数据未知」）。 |
| F2 `--rail*` 死令牌与注释 | 已修 | 两端 `styles/tokens.css` | 删除 `--rail`、`--rail-tight` 及其注释；`--appbar-desktop` 注释改为「服务端页头行高 / 客户端侧栏品牌行高」；服务端文件头的「客户端专用」清单同步。`grep --rail` 只剩历史审查记录。 |
| F3 `.pill` 死样式与镜像注释 | 已修 | 两端 `styles/base.css`、`server/frontend/src/style.css` | 删除 `.pill`、`.pill.half`、`.pill.none` 与段注释里「全局状态位」的表述；服务端消费子集清单去掉 `.pill`，分层说明改「灯、标签」。`git grep 'class="pill'` 零命中。 |
| F4 `RuntimeView` 头注释与实现不符 | 已修 | `views/RuntimeView.vue` | 改为「四张常驻卡（网络、身份、内核、配置与客户端）加按需出现的最近错误」；来源改为「网络页右栏的网络/身份/运行三节」。 |
| F5 面板路由数 10 实为 9 | 已修 | `client/crates/panel/src/lib.rs`、`client/MODULES.md` | 两处统一为「九个」；`router.rs` 原本已是九个，不再重复计数。 |
| F6 `router.rs` 悬空注释 | 已修 | `client/crates/panel/src/router.rs`、`http.rs` | 删掉无对应常量的「自启开关请求体上限（Go 的 4KiB）」；`http.rs` 的「64KiB / 4KiB」改为「64KiB」。 |
| F7 图标描边注释与 `MARK_RECT.fill` | 已修 | `client/frontend/src/icons.ts` | 注释按实际写「24 框、圆角端点，描边 1.55–1.9 按图形微调」；`MARK_RECT` 去掉 `fill`，颜色只留 `MARK_PLATE`。 |
| F8 `DataView` 注释错位/重复/过时 | 已修 | `views/DataView.vue` | 平面三态注释移到 `lampOf` 前；`「取代原来那行…」` 改为当前语义；删除与 `.topo-wrap` 重复的一条注释；`.nodes` 上方注释改为真实约束（上限来自 `.column>.nodes` 的 `max-height`）。 |
| F9 跨端与历史参照失准 | 已修 | `server/frontend/src/style.css`、`views/LogsView.vue` | 服务端顶栏注释改为自洽描述；`sourceOf` 注释改成不变量（后端只写 app 与 core）。 |
| F10 同一动作/判断多处实现 | 已修 | `client.ts`、`refresh.ts`（新增）、`NavRail.vue`、`DataView.vue`、`ServicesView.vue`、`LogsView.vue`、`format.ts` | `reconnectAction()` 收进 `client.ts`，侧栏与网络页共用；手动刷新的忙闲状态抽成 `useManualRefresh()`（三处共用）；`ServicesView` 的 `clock()` 改用 `format.clockTime`；公网 IP 文案抽 `publicIpText`/`publicIpHint`；最近错误抽 `lastErrorOf`。 |
| F11 面板注释以不入库的 Go 面板为参照 | 已修 | `client/crates/panel/src/*` | crate 文档写明「Go 的 …」指 `.client-prototype/`（本机参考、不入库）；`lib.rs` 的「与 MODULES.md 3.7 的签名差异」改为「与 3.7 一致」；`guard.rs`/`assets.rs`/`router.rs`/`tests.rs` 的参照句同步。 |
| F12 契约未登记 `/admin/runtime` | 已修 | `docs/contract/client.md` | 改为「五个板块」，表格补「运行信息 / `/admin/runtime` / 只读快照」一行，设置页的数据说明改为「每 1 s 刷新快照」。 |
| F13 拓扑页裸色值/字号与重复 `.tag` | 已修 | `views/TopologyView.vue` | `#cbd5e1` 改 `var(--faint)`；10.5/11/12/12.5/13px 改 `--fs-xs`/`--fs-sm`/`--fs`；本地 `.tag` 只保留宽度与省略号，形状取 base 的 `.tag`。 |
| F14 搬运时丢了 `title` | 已修 | `views/RuntimeView.vue` | 网络名、内网 IP、设备名的 `dd` 补 `:title`，与同页公网 IP/NAT 一致。 |
| F15 格式噪声 | 已修 | 多文件 | 删除删除代码块留下的连续空行（`DataView`、`LogsView`、`format.ts`）；`SettingsView`、`BrandMark`、`MetricRow`、`PageHead` 补文件末尾换行；`NavRail` 删媒体查询里与基础规则同值的 `.id-grid{font-size}` 与只设宽度的滚动条规则；`client.ts` 行尾空格。 |

## 未修项与说明

| 项 | 处置 | 理由 |
| --- | --- | --- |
| 待确认 1 服务计数只在服务页拉取 | 保持现状 | 属产品取舍：侧栏显示「最近一次」已写进注释；改为全页拉取会给非服务页每秒加一个请求。 |
| 待确认 2 拓扑页默认全选只落一次 | 保持现状 | 与本次主线无关，涉及交互语义，留待单独决策。 |
| 待确认 3 服务端上轮 F9–F15 未逐条复核 | 未处理 | 不在本轮范围；下一轮若要闭环需补跑上一轮探针。 |
| 待确认 4 `client/docs/` 是否登记面板板块 | 未处理 | 面板板块清单的唯一出处是 `docs/contract/client.md`（已补），客户端文档不重复维护同一清单。 |
| 基线提交说明的偏差（F4 附带） | 不改写历史 | `e1153e` 的说明写「身份与运行从设置页搬到独立板块」，与父提交实际（来自网络页右栏）不符。该提交已入库，改写会改变审查记录引用的 SHA，故保留并在本条记录校正。 |

## 构建与测试

均在本机 Windows 执行；`pnpm` 用 `C:\Users\11717\AppData\Roaming\npm\pnpm.cmd`，Go 用 `C:\Program Files\Go\bin` 与 `GOPROXY=https://goproxy.cn,direct`。

| 命令 | 工作目录 | 结果 |
| --- | --- | --- |
| `pnpm typecheck` | `client/frontend` | exit 0 |
| `pnpm test` | `client/frontend` | 20 passed（2 文件） |
| `pnpm build` | `client/frontend` | 通过，69 模块，CSS 30.65 kB / JS 144.82 kB |
| `pnpm test:e2e` | `client/frontend` | **12 passed**（上一轮 11 + 新增深链接回归 1） |
| `pnpm typecheck` | `server/frontend` | exit 0 |
| `pnpm test` | `server/frontend` | 55 passed（4 文件） |
| `go build ./...` | `server` | exit 0 |
| `go test ./... -count=1` | `server` | 全部包 ok |

## 未验证项

- Rust 未编译：本轮 `client/crates/panel` 只改注释（不涉及类型与逻辑），未跑 `cargo check`/`cargo test`；`mesh-panel` 依赖 `frontend/dist` 的 `include_dir!`，全量首编成本高。
- 未启动真实客户端与控制面；面板行为验证来自 e2e 夹具与构建产物。
- 未做视觉回归：`TopologyView` 的字号由裸值换成令牌后尺寸可能有一档变化（10.5→11、12.5→12），未截图比对。
- 未打包、未发布、未对线上设备做任何操作。
