# 控制台前端交叉审查（dead code 为主）

| 项目 | 内容 |
| --- | --- |
| 被审提交 | `4d627009119416e92d4b981e693780074a2ed274` |
| 分支 | `newui` |
| 时间 | 2026-12-04T18:25:57+08:00（Asia/Shanghai） |
| 审查范围 | `server/frontend/` 全部源码（Vue 组件、路由、工具模块、全局与组件样式、依赖清单）；与前端直接相关的 Go 胶水（`api/pages.go`、`web.go`、管理面路由）；上轮修复复核。不涉及客户端仓库、部署与线上环境。 |
| 初始工作区 | 干净（`git status --short` 无输出） |
| 上轮记录 | 审查基线 `6284a74c8976d5100eca8dd76b1dc40b0dad4e31`，修复提交 `fb34a418f65a2431abb26d8233863d10093e5b86`（[上轮 REVIEW.md](../2026-11-30T19-56-08+0800_6284a7/REVIEW.md)） |

## 结论

本轮是前端大改后的第一轮交叉审查，主线按用户要求放在 dead code。**未发现 P0/P1**；3 个 P2 都是「特定时序才出现、但代码可证」的行为问题，建议随本轮修复一并处理。P3 以迁移残留为主：一份从客户端整文件镜像过来的基线样式在服务端只用到一部分、`style.css` 与 `base.css` 互相覆盖、导航从侧栏改顶栏再改路由后留下的孤儿规则与令牌，以及若干「写入了但从没有读者」的成员。

上轮九项修复在本轮 26 个提交里没有被回改，回归测试通过，静态复核全部 accept（见下表）。

## 本轮差异

自审查基线 27 个提交，其中修复提交之后 26 个、19 个触及 `frontend/`。主要改动分组：

| 组 | 提交 | 内容 |
| --- | --- | --- |
| 前端基线 | `e1bbb9c`、`7231914`、`9569921`、`cc2dadf` | 接入双端共用令牌与基线样式；设置、更新、设备详情改用共用分区卡与原语 |
| 导航迁移 | `9058301`、`3206234`、`17a3137`、`4d62700` | 侧栏 → 分段托盘 → 顶部 tab；更新页并入设置页；顶栏顺序调整 |
| 客户端路由 | `c7bd492` | 新增 `vue-router`，地址 `/admin/device`、`/admin/config`、`/admin/log`；Go 静态路由回落 |
| 日志页 | `40c46f5`、`69877b4`、`b897d2d`、`92e787d` | 日志 API 与日志页；样式按客户端重排；悬停覆盖与类别名修正 |
| 服务清单 | `a2748cd`、`7620c5c`、`9c97f1f`、`fb4bdc7` | 服务清单管理面、心跳下发、设置页编辑器 |
| 其余 | `97a1a41`、`854d0ae`、`1025543`、文档与部署若干 | 与前端无直接关系 |

修复提交之后的 Go 改动只落在 `app/app.go`、`app/heartbeat.go`、`app/services.go`、`app/services_test.go`、`db/dump.go`（见下节），前端改动不触碰上轮修复点。

## 上轮修复复核

复核方法：`git diff --stat fb34a41..HEAD -- app db api/settings.go api/devices.go app/publish`，再对照上轮九项的位置与机制逐项静态检查，最后用 `go test ./...` 回归。

| 上轮编号 | 复核结论 | 依据 |
| --- | --- | --- |
| F1 | accept | `db/dump.go` 仅改注释与脚本用法行（`1025543`），`.bail on` 与 `_rebuild_verify` 末尾比对仍在（[db/dump.go:45](../../db/dump.go#L45)、[:74](../../db/dump.go#L74)）；`db/schema_test.go` 失败路径测试通过 |
| F2 | accept | `app/credential.go` 自修复后未改动，`credentialTargets`/`credentialUse`/`ErrCredentialBudget` 与「无设备证据不撤未过期行」逻辑保持（[app/credential.go:150](../../app/credential.go#L150)、[:168](../../app/credential.go#L168)） |
| F3 | accept | 归属补偿入口仍在，`compensateIssue` 先落归属再撤销（[app/credential.go:302](../../app/credential.go#L302)） |
| F4 | accept | `revoking` 状态、先落意向后外部撤销的次序未变（[db/credential.go:19](../../db/credential.go#L19)、[app/credential.go:360](../../app/credential.go#L360)） |
| F5 | accept | `PublishSlots` 仍以 `ctx` 取事务、`readPackageManifest` 每轮检查取消（[db/release.go:163](../../db/release.go#L163)、[app/publish/manifest.go:86](../../app/publish/manifest.go#L86)） |
| F6 | accept | `publish.Verifier` 的独立额度与 `ErrBusy` 未变（[app/publish/publish.go:62](../../app/publish/publish.go#L62)） |
| F7 | accept | 建库单事务、探针表定义核对、内部对象字面前缀均保持（[db/db.go:162](../../db/db.go#L162)、[:247](../../db/db.go#L247)） |
| F8 | accept | 归属锁仍是可按 `ctx` 取消的一格信号量（[app/locks.go:90](../../app/locks.go#L90)） |
| F9 | accept（处置未变） | `App.fetch` 字段仍未恢复；解压窗口文档在根仓库，不在本仓库复核范围。附带：管理面新增的 `services`/`logs` 端点没有补进鉴权遍历测试，见 [F15](#p3f15-testmanagementroutesrequiresession-的路由清单已与实际管理面脱节)。 |

上轮修复的回归测试随 `go test ./...` 通过，详见文末验证记录。

## 发现

### [P2][F1] 发布状态只在登录后取一次，失败后更新页永久显示「尚未发布」

位置：[frontend/src/App.vue:126](../../frontend/src/App.vue#L126)（`loadReleases`）、[App.vue:141](../../frontend/src/App.vue#L141)（唯一调用点）、[frontend/src/components/SettingsView.vue:196](../../frontend/src/components/SettingsView.vue#L196)、[frontend/src/components/UpdatesView.vue:233](../../frontend/src/components/UpdatesView.vue#L233)。

触发：登录后的第一次 `GET /api/admin/releases` 失败（网络抖动、管理面 5xx、代理超时）。`loadReleases` 的 catch 把非 401 错误交给 `handleReadError`，后者返回 false 后什么也不做，`releases` 保持 `null`；此后没有任何重试：设备列表有 5 秒轮询，但发布状态只在 `enterConsole` 里取一次，设置页自己也不取（详情页的 `api.getReleases` 只用于设备详情提示，且失败同样被吞掉）。

实际结果：更新页把每个平台都渲染成「尚未发布」，地址/签名输入框为空，清除按钮因 `releaseOf(platform)` 为 null 而不显示；设备详情里的自动更新说明变成「这个平台还没有发布记录」。管理员可能因此重复发布或误以为发布记录丢失，只有整页刷新（重新登录流程）才能恢复。这与 [frontend/src/components/UpdatesView.vue:51](../../frontend/src/components/UpdatesView.vue#L51) 的设计前提相反——那里默认 `releases` 是可信的当前状态。

修法建议：把发布状态纳入与设备列表相同的取数纪律（进入设置/更新面板时拉取一次，失败可重试）；或在 `enterConsole` 失败时保留错误态并在更新页显式提供「重试」，不要用 `null` 静默表示「没有发布」。

### [P2][F2] 新建设备请求在途时对话框可被关闭，创建结果与地址面板丢失

位置：[frontend/src/components/NewDeviceDialog.vue:35](../../frontend/src/components/NewDeviceDialog.vue#L35)（遮罩关闭不判 busy）、[:84](../../frontend/src/components/NewDeviceDialog.vue#L84)、[:90](../../frontend/src/components/NewDeviceDialog.vue#L90)（成功后展示地址的 `locked` 面板），对照 [ConfirmDialog.vue:13](../../frontend/src/components/ConfirmDialog.vue#L13) 与 [ConfigEditDialog.vue:23](../../frontend/src/components/ConfigEditDialog.vue#L23) 都对 `busy/saving` 做了拦截。

触发：点「创建设备」后，在响应回来之前点遮罩、按 Esc 或点「取消」。App 的全局 Escape 只调用 `closeOverlays()`（[App.vue:208](../../frontend/src/App.vue#L208)），遮罩回调不判断 `busy`，「取消」按钮在 `busy` 时也没有禁用（[NewDeviceDialog.vue:163](../../frontend/src/components/NewDeviceDialog.vue#L163)）。

实际结果：对话框关闭，但请求继续；成功后的 toast 与列表刷新仍会发生，而显示「已创建，地址 X：点保存并连接」的那块面板（`locked`）再也看不到。管理员可能认为没有创建成功而重试，服务端会以 `pubkey_in_use` 拒绝同一个公钥，等于在正常创建成功后收到一个冲突错误。

修法建议：`useOverlayClose` 与 Escape 都加 `if (busy.value) return`（成功后 `locked` 状态允许关闭，因为此时已无在途请求）；或在提交期间把关闭动作排队到请求结束。

### [P2][F3] 日志页轮询没有代次保护，慢响应会覆盖较新的快照

位置：[frontend/src/components/LogsView.vue:33](../../frontend/src/components/LogsView.vue#L33)（`load` 无条件写 `entries`）、[:55](../../frontend/src/components/LogsView.vue#L55)（`setInterval` 每 5 秒直接发起下一次）。

触发：某次 `GET /api/admin/logs` 超过 5 秒（慢代理、管理面排队）。第二次请求先返回并落地，第一次随后返回，把 `entries` 覆盖成更旧的快照。

实际结果：日志区短暂回退到旧内容，底栏「共 N 行」与滚动位置跟着跳；在「跟随中」状态还会把视口滚到旧快照底部。下一次轮询会纠正，但用户正好复制日志时会拿到过期内容。设备列表在 [App.vue:44-47](../../frontend/src/App.vue#L44) 用 `Sequence` 明确处理了同类逆序问题，日志页没有跟上。

修法建议：复用 `Sequence`（或「在途则跳过本轮」的 busy 标记）只让最新一次响应落地；同时保留手动刷新优先于轮询的既有语义。

### [P3][F4] `styles/base.css` 整段从客户端镜像，但服务端模板从未使用其中大量原语

位置：[frontend/src/styles/base.css](../../frontend/src/styles/base.css)。证据：自 `e1bbb9c`（面板：接入双端共用的令牌与基线样式）整文件引入，此后没有任何提交使用过这些类；本轮探针 [scripts/audit-css.mjs](scripts/audit-css.mjs) 对全部 `.vue` 模板/脚本字符串与 CSS 选择器做交叉比对，以下选择器里**每一个 class 名**在源码中都不出现：

| 行 | 死规则 |
| --- | --- |
| 11-12 | `.num,dd,time` 组（`.tnum` 仍在用，`dd/time` 元素全仓没有）、`[hidden]`（没有元素使用 hidden 属性） |
| 37-49 | `.list`、`.row` 及全部 `.row …` 派生规则（含 `.row.quiet`、`.row .num`） |
| 53-59 | `.dot-sep`、`.lat` 与四档 `.lat.latency-*` |
| 66-67 | `.lamp.pending` 与只被它使用的 `@keyframes pulse` |
| 70-73 | `.pill` 与 `.pill.half/.none/.pending` |
| 77-80 | 仅 `.tag` 被使用；`.tag.ok` 从未出现 |
| 85-93 | `.btn` 本体只有日志页工具栏在用；`.btn.primary`、`.btn.quiet`、`.btn.danger` 没有任何元素同时具备两个 class（全局按钮走 `style.css` 的 `button.primary` 等） |
| 113-121 | `.kv` 全部规则（`<dl>/<dt>/<dd>` 全仓没有） |
| 124-128 | `.notice.error/.warn/.info` 与 `.notice .end` 从未命中；服务端唯一的 `.notice`（[DevicesView.vue:624](../../frontend/src/components/DevicesView.vue#L624)）不带修饰类 |

修法建议：`base.css` 头注释声明「与 client/frontend/src/styles/base.css 逐字一致」，删除会破坏这条镜像约定。二选一：保留镜像并在注释里列出服务端实际消费的子集（当前是 `.page`、`.metrics`、`.lamp`、`.tag`、`.segmented`、`.section`、`.empty`、`.btn`、`.num/.tnum` 的一部分），让后来者知道其余是给客户端用的；或裁剪本文件的这些段并同步修改镜像说明。不建议原样保留而不作说明。

### [P3][F5] `base.css` 与 `style.css` 重复定义同一批规则，靠导入顺序覆盖生效

位置与对照（`style.css` 顶部 `@import` 两份样式，随后写服务端自己的规则，因此同名声明以后者为准）：

| 规则 | base.css | style.css | 状态 |
| --- | --- | --- | --- |
| `*`、`html,body,#app`、`body` | 4-8 | 7-23 | 逐项重复声明；`body` 两处都设了颜色与字体 |
| `.page-head`、`.page-title`、`.page-sub`、`.page-actions` | 19-22 | 175-183 | 前三组逐字相同；`.page-title` 在 base 里另有 `margin`/`line-height`，style 只重复字号那几项 |
| `button` | 84 | 186-221 | base 只写 `font-family`，被 style 同名声明覆盖 |
| `.notice` | 124-128 | 299-312 | 两份定义冲突：base 是中性提示条 + 三个修饰类，style 改成常驻橙色提示条；实际只有 style 那份生效，base 除 `font-size` 外全部被覆盖 |

实际结果：当前渲染没有问题（导入顺序固定），但任何调整导入顺序、把样式拆进 scoped 或删掉其中一份，都会静默改变页面外观；两份 `.notice` 的语义已经分叉（一份是「提示 + 修饰词」，一份是「固定警告条」），后来者无法判断该用哪套修饰类。

修法建议：`style.css` 只保留服务端独有形状；删除与 base 逐字重复的四组规则；`.notice` 收敛为一处（若服务端只要警告条，直接在 base 的 `.notice.warn` 上表达，而不是另写一份同名规则）。

### [P3][F6] `style.css` 里三条早已失去引用的规则

| 位置 | 规则 | 死亡证据 |
| --- | --- | --- |
| [style.css:702](../../frontend/src/style.css#L702) | `.edit-form` | 最后一次使用在 `ebfa133`（设备详情改为行内展开，配置文件编辑拆成弹窗）被移除；该提交早于本轮基线，规则留在原地。当前全仓 `grep edit-form` 只命中这条 CSS。 |
| [style.css:758](../../frontend/src/style.css#L758) | `.key-value` | 引用随 `475ed0f`（注册改为公钥认领）的详情卡重做为 `.key-box` 后消失；全仓无 `key-value` 类名。 |
| [style.css:810](../../frontend/src/style.css#L810) | `.callout.warn` | 自 `be4015d` 引入起就没有模板使用；当前三处 callout 都是 `class="callout"`（[DeviceDetail.vue:345](../../frontend/src/components/DeviceDetail.vue#L345)、[:438](../../frontend/src/components/DeviceDetail.vue#L438)、[:439](../../frontend/src/components/DeviceDetail.vue#L439)）。 |

修法建议：删除；若 `.callout.warn` 是为「离线设备轮换凭据」的提示准备的，就改用 `notice.warn` 或显式加上修饰类。

### [P3][F7] 六个设计令牌在服务端没有任何 `var()` 引用

位置：[frontend/src/styles/tokens.css:61](../../frontend/src/styles/tokens.css#L61)（`--appbar`）、[:63](../../frontend/src/styles/tokens.css#L63)（`--sidebar`）、[:64](../../frontend/src/styles/tokens.css#L64)（`--rail`）、[:66](../../frontend/src/styles/tokens.css#L66)（`--rail-tight`）、[:67](../../frontend/src/styles/tokens.css#L67)（`--tabbar`）、[:68](../../frontend/src/styles/tokens.css#L68)（`--touch`）。探针统计：文件内定义 53 个令牌，其中 6 个没有任何引用。

来源不同：`--sidebar` 曾是 `.shell` 网格（`e1bbb9c` 引入）的唯一消费者，`17a3137` 撤掉侧栏、删除该网格后成为孤儿；其余五个是随同一次镜像从客户端带过来的，服务端从未使用。文件头注释同样声明与客户端「逐字一致」，处理取舍同 F4。

修法建议：保留镜像则在注释里标明「服务端未引用的客户端令牌」；否则删除这六个并同步镜像说明。不建议只删 `--sidebar` 而不动其余五个，那会让「哪些是给客户端的」更难判断。

### [P3][F8] `api.setDeviceGroup` 自加入起就没有调用者

位置：[frontend/src/api.ts:287](../../frontend/src/api.ts#L287)。全仓检索 `api.setDeviceGroup(` 命中 0 次；设备改分组走的是 `api.saveLayout` → `PUT /api/admin/layout`（[DevicesView.vue:412](../../frontend/src/components/DevicesView.vue#L412)）。该方法是 `ceec06e`（设备分组与拖拽排序）随 `saveLayout` 一起加入的，同期没有调用点，属于出生即死。

实际影响：多一份需要跟着契约维护的请求形状（`groupId`），但没有任何路径验证它，若将来有人误用不会有人发现它是否仍与后端一致。

修法建议：删除；或如果保留「单设备改分组」能力，在拖拽落点只有一台设备时真正使用它并加回归验证。

### [P3][F9] `router.ts` 的 `component` 字段与三个视图 import 是死代码

位置：[frontend/src/router.ts:2-4](../../frontend/src/router.ts#L2-L4)（导入 `DevicesView/LogsView/SettingsView`）、[:15-17](../../frontend/src/router.ts#L15-L17)（路由记录的 `component`）。证据：全仓没有 `<RouterView>`/`router-view`；视图由 App 按 `route.name` 手动渲染（[App.vue:23](../../frontend/src/App.vue#L23) 的 `page` 计算属性、[App.vue:287-305](../../frontend/src/App.vue#L287-L305)）。路由记录的 `component` 只有在 `RouterView` 渲染时才会被实例化，因此这三个字段与对应导入只起到「把组件再导入一次」的作用（打包会去重，无运行时开销，但属于无效果代码）。该结构由 `c7bd492` 引入。

实际结果：没有功能错误；但后来者若在 App 里加一个 `<RouterView>` 或改成 `RouterView` 渲染，会同时出现两份视图实例，且「地址 → 视图」的映射有两个事实来源（`component` 与 App 的 `v-if`）。

修法建议：二选一并只留一处：要么 App 改用 `<RouterView>` 并删掉 App 里的三个 `v-if` 分支；要么从路由记录去掉 `component`（保留 `name` 与 `meta`），把「地址 → 视图」的注释改成与实现一致。

### [P3][F10] 只写不读的成员、只为测试存在的字段与未被消费的 emit 载荷

| 位置 | 成员 | 证据 |
| --- | --- | --- |
| [ConfirmDialog.vue:9](../../frontend/src/components/ConfirmDialog.vue#L9) | `disabled?: boolean` prop | 两个调用点（[DeviceDetail.vue:424](../../frontend/src/components/DeviceDetail.vue#L424)、[:445](../../frontend/src/components/DeviceDetail.vue#L445)）都不传；模板里 `:disabled="busy \|\| disabled"` 的右半永远为 false |
| [logformat.ts:12](../../frontend/src/logformat.ts#L12) | `LogEntry.parsed` | 生产代码没有读者，只有 [logformat.test.ts:17](../../frontend/src/logformat.test.ts#L17)、[:27](../../frontend/src/logformat.test.ts#L27)、[:33](../../frontend/src/logformat.test.ts#L33) 断言；属于「只为测试存在的生产字段」 |
| [api.ts:161-166](../../frontend/src/api.ts#L161-L166) | `ApiError.code` | 构造时赋值，全仓没有读取（`grep "\.code"` 只命中赋值与 `errorFrom` 内部局部变量） |
| [NewDeviceDialog.vue:14](../../frontend/src/components/NewDeviceDialog.vue#L14)、[:90](../../frontend/src/components/NewDeviceDialog.vue#L90) | `created: [name: string]` 载荷 | 父级 [App.vue:195](../../frontend/src/App.vue#L195) 的 `onCreated()` 不接收参数，名称没人用 |

修法建议：删除 `disabled`、`code`、emit 载荷，或真正使用它们；`parsed` 若测试需要，改为断言可观察行为（例如解析失败行的渲染文本）而不必暴露该字段。

### [P3][F11] 模板里挂了没有任何规则的 class 名

| 位置 | class | 说明 |
| --- | --- | --- |
| [DevicesView.vue:653](../../frontend/src/components/DevicesView.vue#L653) | `is-dragging`、`is-sorting` | 动态绑定，但全仓 CSS 没有这两个类，也没有 JS 读取；拖拽中想要的视觉差异完全没生效 |
| [DeviceRow.vue:90](../../frontend/src/components/DeviceRow.vue#L90) | `live-text` | 无规则；承载它的文字样式来自父级 `.live` |
| [DeviceRow.vue:93](../../frontend/src/components/DeviceRow.vue#L93) | `cell cfg` | 没有 `.cell.cfg` 规则（`.cell` 已足够），列宽完全由 grid 轨道决定 |
| [DeviceGroupHead.vue:101](../../frontend/src/components/DeviceGroupHead.vue#L101)、[format.ts:47](../../frontend/src/format.ts#L47) | `lamp idle` | CSS 没有 `.lamp.idle`；离线态只是 `.lamp` 的默认灰底。静态模板与函数返回值都写成 `lamp idle`，读起来像有一档专门的规则，实际没有 |

修法建议：`is-dragging/is-sorting` 要么补规则（拖拽中禁用 hover 高亮/改光标），要么删绑定；`live-text`、`cfg` 删除；`lamp idle` 要么定义 `.lamp.idle { background: var(--lamp-idle) }` 让名字与行为一致，要么统一去掉 `idle`。

### [P3][F12] 非指纹静态文件（favicon）被标一年 immutable 缓存

位置：[api/pages.go:55-58](../../api/pages.go#L55-L58)。`handleAsset` 对嵌入构建里所有存在的文件统一设置 `Cache-Control: public, max-age=31536000, immutable`，注释理由是「Vite 会给资源加指纹」。这个理由只对 `assets/` 下的产物成立；`frontend/public/` 的文件原样复制、文件名不含哈希：[frontend/public/favicon.svg](../../frontend/public/favicon.svg) 在构建产物里就是 `dist/favicon.svg`（本次 `pnpm build` 已确认），入口文档以固定地址 `/admin/favicon.svg` 引用（[frontend/index.html:6](../../frontend/index.html#L6)）。

触发：浏览器已经访问过控制台之后，favicon 再更新（本轮 `3e516b4` 就换过一张）。实际结果：旧图标最长一年不变，刷新页面也不会重新取（immutable），只能换浏览器/清缓存。`index.html` 本身已经正确使用 `no-store`，同一条理由没有覆盖到 public 目录。

修法建议：只对 `assets/` 前缀或含内容哈希的文件给 immutable；public 目录的文件（当前只有 favicon）用 `no-cache` 或短缓存，或把 favicon 也纳入 Vite 指纹（例如放进 `assets/` 由构建改写引用）。

### [P3][F13] 可访问性硬伤：分组头、对话框与顶栏 tab

均可在源码证明，未做读屏实测。

1. **分组头把 `aria-expanded` 放在 `<header>` 上**：[DeviceGroupHead.vue:61-68](../../frontend/src/components/DeviceGroupHead.vue#L61-L68)。`header` 的隐式角色是 banner，不支持 `aria-expanded`；整行虽绑定了 Enter/Space（[:51-57](../../frontend/src/components/DeviceGroupHead.vue#L51-L57)），但读屏不会播报「已展开/已收起」。而整行里又嵌了改名/删除按钮，不能简单加 `role="button"`。建议把「分组名 + 统计 + 折叠箭头」包成一个真正的 `<button :aria-expanded>`，操作按钮放在它外面。
2. **三个对话框没有可访问名称与焦点管理**：[ConfirmDialog.vue:30](../../frontend/src/components/ConfirmDialog.vue#L30)、[ConfigEditDialog.vue:101](../../frontend/src/components/ConfigEditDialog.vue#L101)、[NewDeviceDialog.vue:110](../../frontend/src/components/NewDeviceDialog.vue#L110) 都只有 `role="dialog" aria-modal="true"`，标题 `h2` 没有 id、也没 `aria-labelledby`；打开时不移动焦点，Tab 会继续走到被遮住的背景内容。Esc 已通过捕获阶段监听正确处理（见 [ConfirmDialog.vue:18-25](../../frontend/src/components/ConfirmDialog.vue#L18-L25)），缺的是名称、初始焦点与 Tab 约束。
3. **顶栏导航没有当前页语义**：[App.vue:262-268](../../frontend/src/App.vue#L262-L268) 的 tab 只靠 `.on` 变色；建议对选中项加 `aria-current="page"`（或把容器声明为 tablist 并用 `aria-selected`），抽屉里的同一组按钮同理（[App.vue:275-284](../../frontend/src/App.vue#L275-L284)）。

### [P3][F14] 设置页草稿在切走顶栏 tab 时静默丢失

位置：[SettingsView.vue:28-29](../../frontend/src/components/SettingsView.vue#L28-L29)（模板与服务草稿是组件内 `ref`）、[App.vue:296-304](../../frontend/src/App.vue#L296-L304)（`v-else-if` 渲染，离开设置页即卸载组件）。`settingsPanel` 被提到 App 保持住了，但草稿没有；页面内的「未保存的改动」状态（[SettingsView.vue:58-64](../../frontend/src/components/SettingsView.vue#L58-L64) 的 `stateText`、[:231](../../frontend/src/components/SettingsView.vue#L231) 的 `save-state`）只覆盖三个子项之间切换。

复现：在设置页的模板编辑框里输入一行 → 点顶栏「设备」→ 再点回「设置」→ 编辑框回到上次保存的内容，没有任何提示。服务定义编辑框也一样。

修法建议：把两份草稿上提到 App（或一个按 `panel` 存草稿的 composable），或在离开设置页时用确认框拦截；至少不要只对子项切换给出「未保存」提示，却对真正会丢数据的顶栏切换保持沉默。

### [P3][F15] `TestManagementRoutesRequireSession` 的路由清单已与实际管理面脱节

位置：[api/regress_test.go:75-92](../../api/regress_test.go#L75-L92)。测试注释声称「walk the whole admin surface」，清单只有 13 条；[`AdminHandler`](../../api/api.go#L146-L181) 实际注册 22 条管理路由。缺的是：`GET/PUT /api/admin/services`（本轮 `a2748cd` 新增）、`GET /api/admin/logs`（本轮 `40c46f5` 新增）、`GET/POST/PUT/DELETE /api/admin/groups`、`PUT /api/admin/layout`、`PUT /api/admin/devices/{id}/group`（这几条 `ceec06e` 起就存在）。

影响：这些端点当前都由 `s.admin` 包裹（逐个查过 [api/api.go:155-178](../../api/api.go#L155-L178)），所以不是安全漏洞；但「新增管理端点必须被鉴权测试覆盖」这条回归约束已经失效，本轮新增两个端点时也没有人补清单。

修法建议：把路由声明收敛到一个可枚举的注册表，测试直接遍历它；或至少把清单补全并在测试里断言路由条数与注册表一致，避免下次再加端点时静默漏检。

## 待确认

- `isRoutePath` 的边界（[api/pages.go:74](../../api/pages.go#L74)）只按「有扩展名 / 在 assets/ 下」判断：请求 `/admin/assets`（目录本身）或任何无扩展名的未知路径都会拿到入口文档 200，而不是 404。对正常浏览器路由无影响，这是否算可接受的探测面收敛，留给主线判断。
- `frontend/src/styles/base.css` 头注释称与 `client/frontend/src/styles/base.css` 逐字一致；本轮未跨仓库比对，镜像是否已经漂移无法从本仓库证明。若一致，F4/F7 的裁剪需要两端同步。
- 未使用令牌的取舍（F7）属于跨端镜像契约，是「保留并注明」还是「裁剪并改注释」，需要主线决定，不属于前端单独能拍板的事项。

## 未验证项

- 未启动「后端 + 前端 dev server」做浏览器 E2E：路由直达/刷新/前进后退、拖拽落点与自动滚动、窄屏抽屉、Escape 的分层关闭、日志跟随滚动均只有静态依据。
- 未做视觉与窄屏回归（900/760/560 三档断点）的截图比对。
- 未跑 `go vet` 与 `go test -race`。
- 未部署/未在真实 embed 产物上验证；`go test ./...` 使用的是本地 `frontend/dist`（本轮 `pnpm build` 刚重新生成，目录被 git 忽略）。
- F1/F2/F3 均由代码路径证明，未注入网络故障做实际复现。
- 未做读屏或键盘实测，F13 仅依据源码语义。

## 验证记录

环境：工作目录 `S:\local\repos\mesh\server`；pnpm 用 `C:\Users\me\AppData\Roaming\npm\pnpm.cmd`；Go 用 `C:\Program Files\Go\bin`，`GOTELEMETRY=off`、`GOFLAGS=-buildvcs=false`。

| 项目 | 命令 | 结果 |
| --- | --- | --- |
| 基线 | `git status --short`、`git rev-parse HEAD`、`git log --oneline 6284a7..HEAD` | 初始工作区干净；HEAD `4d62700`；范围 27 个提交 |
| 类型检查 | `pnpm typecheck`（`vue-tsc --noEmit`） | 退出码 0，无输出 |
| 前端单测 | `pnpm test`（vitest run） | 4 个文件、55 个用例全部通过（template 34、format 11、sequence 4、logformat 6） |
| 前端构建 | `pnpm build` | 成功：66 个模块，`dist/index.html` 0.48 kB、CSS 34.05 kB、JS 206.28 kB |
| 服务端测试 | `go test -count=1 ./...` | 13 个包全 ok（`main`、`api`、`app`、`app/publish`、`builtin`、`core`、`db`、`httpx`、`logbuf`、`signing`、`text` 等），其余 4 个包无测试文件 |
| 探针 | `node code-reviews/2026-12-04T18-25-57+0800_4d6270/scripts/audit-css.mjs frontend` | 377 条顶层规则中 25 条所有 class 均未被引用；53 个令牌中 6 个无引用 |
| 探针 | `node code-reviews/2026-12-04T18-25-57+0800_4d6270/scripts/audit-duplicate-css.mjs` | 列出 base.css 与 style.css 的重复选择器（用于 F5） |
| 探针 | `node code-reviews/2026-12-04T18-25-57+0800_4d6270/scripts/audit-exports.mjs` | 导出符号交叉引用；无外部引用的导出均为自身模块消费的契约类型 |

## 探针脚本

`scripts/` 下三份脚本只读取源码、不修改任何文件，可按上表命令重跑：

| 脚本 | 用途 |
| --- | --- |
| [audit-css.mjs](scripts/audit-css.mjs) | 抽取 CSS 选择器、模板/脚本里的 class 字符串与 `var(--x)` 引用，输出未使用选择器、未使用令牌与未出现过的 class 名 |
| [audit-duplicate-css.mjs](scripts/audit-duplicate-css.mjs) | 列出 `base.css` 与 `style.css` 中重复定义的顶层选择器及两处声明 |
| [audit-exports.mjs](scripts/audit-exports.mjs) | 统计 `src/*.ts` 的导出符号在其它文件中的引用次数 |

本轮只新增本审查目录（REVIEW.md 与 scripts/），未修改生产、测试或部署文件，未提交。