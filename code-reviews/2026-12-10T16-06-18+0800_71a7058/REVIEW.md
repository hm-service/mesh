# 文案审查

| 项 | 值 |
| --- | --- |
| 被审提交 | 71a70587d07cb8c40c4d05a95bc00246a85fe9e5（短号 71a7058） |
| 分支 | main |
| 审查时间 | 2026-12-10T16:06:18+08:00（Asia/Shanghai） |
| 审查范围 | 入库文档：README.md、DESIGN.md、docs/**/*.md、client/ 与 server/ 下的 README/DESIGN/MODULES/docs；本机文档：AGENTS.md、PENDING.md、build/README.md、.tmp/new-ui/README.md；文案正源：client/crates/text/lang/{chinese,english}.lang、server/text/lang/{chinese,english}.lang、server/text/ids.go；界面文案：client/frontend/src 与 server/frontend/src 的中文串；代码注释：client/crates/**/*.rs、server/**/*.go、client/easytier/mini.patch 头部 |
| 开始审查时工作区状态 | 干净（git status --porcelain 无输出；HEAD 71a7058）；审查结束时复核仍干净 |
| 方法 | 先读 README.md、DESIGN.md、docs/README.md、AGENTS.md 建立术语与语气基线，再按目录通读文档；用正则抓两端前端中文串与注释（口语词、演进叙述、旧实现参照）；对四份 .lang 用脚本比对键集、占位符编号、半角标点与句尾标点；事实类发现逐条回读代码/配置取证 |

## 结论

本提交的文案层面共 **39 条**发现：**P1 0 条**、**P2 7 条**、**P3 32 条**。

本轮严格限定在文案：只审文字是否与代码/契约相符、是否冗余口语、术语是否统一、排版标点、文档结构、界面文案与代码注释的表述；不审逻辑缺陷、性能、测试覆盖与依赖版本。P1 为空：没有发现会让读者照做后装错/连错/删错的文案。P2 全部是事实不符（版本号、文件位置、容量、可开关性、示例命令、板块与状态词），会让照文档操作的人走错第一步；其余为可读性与一致性。

## 基线偏差

仓库里写明了写作与文案规范，实际文本与这些规范对不上，偏差本身是后面多数发现的根因：

- AGENTS.md:181-182 要求「文档只描述当前实现…单段控制在三四行以内」；实际 server/DESIGN.md:52（8 行）、:138（10 行）、client/MODULES.md:196（9 行）都是整屏一段（见 F26）。
- AGENTS.md:203 规定界面「状态只用四档灯色与『通 / 不通 / 待定』」；实际两端整机状态各有自己一套词，与控制台/面板文档也不一致（F7、偏好项 2）。
- .tmp/new-ui/README.md:3 自述「本文只记录当前设计」；同文件 :82、:103、:131-154 记录的是改造历史（F27）。
- docs/i18n.md:23-25 要求中文用全角标点、术语保留原形；实际前端界面有两处半角冒号（F23），语言清单同类条目的句尾标点不一致（F24）。
- server/text/README.md:22 与 server/text/ids.go:5 对同一类文案的字段叫法不同（message / detail），而契约里是 detail（F9）。
- client/frontend/src/format.ts:6、:33 用注释声明「界面上不再出现『控制面』」「托盘与面板共用这一套词」，实际同源 26 处写「控制面」（其中界面文案 15 处）、托盘用 Mesh/VPN（F14、F36）。
- AGENTS.md 同时定「文档只描述当前实现」与「DESIGN.md 写为什么这么做、放弃了什么」，两条在 DESIGN.md 上直接冲突，本轮把 DESIGN.md 的演进叙述降为偏好项，未计为缺陷。

## 发现

### [P2][F1] README 的工具链版本落后于实际

位置：[README.md:43-44](../../README.md#L43-L44)
类型：A 事实不符
原文：表格两行：Rust 写 `client/rust-toolchain.toml`（1.100.0），Go 写 `server/go.mod`（1.27.3）
问题：client/rust-toolchain.toml:5 是 `channel = "1.100.1"`，server/go.mod:3 是 `go 1.27.4`。读者按这张表核对本机工具链会得出「我装新了」或「该降级」的错误结论。
建议：两格改为「（1.100.1）」与「（1.27.4）」。

### [P2][F2] 服务端设计文档把设计变量的位置写错

位置：[server/DESIGN.md:18](../../server/DESIGN.md#L18)
类型：A 事实不符
原文：设计变量集中在 `frontend/src/style.css`，不引入组件库。
问题：设计变量现在在 server/frontend/src/styles/tokens.css（47 个 `--*` 定义，与 client/frontend/src/styles/tokens.css 逐字镜像，见 .tmp/new-ui/README.md:86-87、:151）；server/frontend/src/style.css 只放服务端独有的规则。照这句改样式会改错文件。
建议：「设计变量集中在 `frontend/src/styles/tokens.css`（客户端同名文件的逐字镜像），服务端独有的规则写在 `frontend/src/style.css`；不引入组件库。」

### [P2][F3] 客户端日志队列容量写成控制面的 1024

位置：[client/DESIGN.md:175-176](../../client/DESIGN.md#L175-L176)
类型：A 事实不符
原文：写一行时同时落盘与放进进程内的环形队列（最近 `1024` 行），队列随进程重启清空。
问题：客户端是 200 行：client/crates/engine/src/log.rs:28 `const TAIL_LINES: usize = 200;`，测试 log.rs:363 断言「n 越界时用默认 200」，docs/contract/client.md:116 也写「最多 200 行内存记录」。1024 是控制面的缓冲（server/DESIGN.md:14）。面板日志条数与内存容量因此被说大 5 倍。
建议：「环形队列（最近 `200` 行）」。

### [P2][F4] 本机文档说开机自启可以开关，实际没有开关

位置：[AGENTS.md:35-36](../../AGENTS.md#L35-L36)
类型：A 事实不符
原文：托盘与设置页都能开关，状态以系统里有没有这条任务为准。
问题：设计上明确没有开关：client/DESIGN.md:52「没有开关，自启跟着进程的生命周期走：启动时注册，用户从托盘或面板退出时注销」；client/frontend/src/views/SettingsView.vue:147「开机自启没有开关…这里只如实报告此刻的状态」，设置页只有只读展示。AGENTS.md 是本机日常依据，照它去找开关会白找。
建议：「托盘与设置页只显示这条任务此刻在不在，没有开关；客户端启动时注册，用户从托盘或面板主动退出时注销。」

### [P2][F5] 文档图的渲染示例按当前文档跑不出任何图

位置：[build/README.md:91-92](../../build/README.md#L91-L92)
类型：A 事实不符
原文：`.\build\render-mermaid.ps1 -Source client\docs\flows.md -OutDir $env:TEMP\flows` / `... -Only startup   # 只渲一张`
问题：脚本要求标题形如「## N. 文字（slug）」，且「标题里没有全角括号的块跳过」（build/render-mermaid.ps1:7、:66-67、:84）；client/docs/flows.md 的四个标题（:5、:24、:33、:42）都不带括号，按示例执行只会打印「跳过第 N 块」，`-Only startup` 也无从匹配。全仓库当前没有任何 mermaid 标题带（slug）。
建议：示例改成先补标题再渲染，例如把 flows.md:5 改成「## 0. 启动与实例归属（startup）」；或把该节改成「只在需要出图时给对应标题补（slug），slug 就是 `-Only` 的取值」。

### [P2][F6] UI 框架文档把客户端的板块数与路由写少了一块

位置：[.tmp/new-ui/README.md:28](../../.tmp/new-ui/README.md#L28)
类型：A 事实不符
原文：两端是同一套导航，只是板块数不同（客户端四块，服务端三块：设备 / 日志 / 设置）。
问题：客户端是五块：client/frontend/src/router.ts:15-19 与 components/NavRail.vue:101-105 列出 网络 / 服务 / 日志 / 运行信息 / 设置；docs/contract/client.md:110 也写「五个板块」。同文件 :32-34 的路由清单同样漏了 `/admin/runtime`。
建议：改「客户端五块（网络 / 服务 / 日志 / 运行信息 / 设置）」，路由句补 `/admin/runtime`。

### [P2][F7] UI 框架文档的状态词与界面、单测都不一致

位置：[.tmp/new-ui/README.md:111-113](../../.tmp/new-ui/README.md#L111-L113)
类型：A 事实不符
原文：`control` 行「控制面已连接」，`vpn` 行「仅 VPN 可达」
问题：界面实际是「主控已连接」「仅节点可达」（client/frontend/src/format.ts:36-37），单测同样断言这两个词（format.test.ts:58-59）。框架文档是改文案的依据，照它改会和测试冲突。
建议：两格改成「主控已连接」「仅节点可达」；若反过来要统一成文档这套，必须同时改 format.ts、format.test.ts 与本文件，并在 DESIGN 里记一句取舍。

### [P3][F8] 客户端文档把仓库内的 build/ 说成仓库根外

位置：[client/README.md:35](../../client/README.md#L35)
类型：A 事实不符
原文：出包、交叉编译与发布用仓库根外的 `build/` 脚本，见根 `AGENTS.md`「构建与发布」。
问题：build/ 就在仓库根目录下，只是不入库（AGENTS.md:21「build/ 出包脚本（不入库）」、README.md:68「出包脚本在 build/，不入库」）；根目录树里也列着 build/。「仓库根外」会让读者去上级目录找。
建议：「出包、交叉编译与发布用仓库根下不入库的 `build/` 脚本。」

### [P3][F9] 服务端文案清单把错误字段名写成 message

位置：[server/text/lang/chinese.lang:5](../../server/text/lang/chinese.lang#L5)
类型：A 事实不符
原文：# 类取 text（响应里的 message）或 error（Go error 的文案）。
问题：错误对象里这个字段叫 `detail`（docs/contract/admin-api.md:5、:117；docs/README.md:18「API 错误对象含机器可读的 `code`，可附…`detail`"）；server/text/ids.go:5 自己也写「类 text 是响应里的 detail」。
建议：「类取 text（响应里的 detail）或 error（Go error 的文案）。」

### [P3][F10] 安全文档把三件事拼进一段，末句与上文重复

位置：[docs/security.md:30](../../docs/security.md#L30)
类型：B 冗余
原文：…签名覆盖的内容及各阶段的校验见[发布与自动更新](contract/updates.md#发布签名)。控制面失陷仍可阻断发布、改变下载地址或修改展示文案。新工件须通过内置发布公钥验签。
问题：一段里塞了三件事：安装完整性的结论、控制面失陷的影响（DESIGN.md:99-102 的论述）、验签要求（:28-29 已讲过）。读者抓不到本节的落点。
建议：本节收尾改成一句：「控制面失陷仍可阻断发布或改写下载地址；工件真伪由内置发布公钥判定，签名域与失败结果见[发布与自动更新](contract/updates.md#发布签名)。」

### [P3][F11] 同一「令牌逐字镜像」约定在同一文档讲了三遍

位置：[.tmp/new-ui/README.md:86-87](../../.tmp/new-ui/README.md#L86-L87)
类型：B 冗余
原文：唯一事实来源是 `client/frontend/src/styles/tokens.css`；服务端 `styles/tokens.css` 是它的逐字镜像（见"服务端对齐"）。
问题：同一约定又出现在 :151 第 1 条（「styles/tokens.css 与 styles/base.css 是客户端同名文件的逐字镜像」）与 :158（「现取『两端各存一份、内容逐字一致』」），三处措辞不同，改一处必漏两处。
建议：只在「3. 令牌」保留一句（「客户端 `styles/tokens.css` 是源，服务端 `styles/tokens.css` 与 `base.css` 是逐字镜像」），:151 与 :158 两处删除或改为「见 3. 令牌」。

### [P3][F12] 设计文档用口语词「踢掉」描述撤销生效

位置：[DESIGN.md:29](../../DESIGN.md#L29)
类型：C 口语化
原文：凭据可以撤销——种子把公钥从可信列表里去掉，全网在几秒内把它踢掉。
问题：「踢掉」是口语，且与前句「撤销」同义重复。
建议：「凭据可以撤销——种子把公钥从可信列表移出，几秒内全网生效。」

### [P3][F13] 注释用「人话」形容文案生成

位置：[client/crates/core/src/probe.rs:69](../../client/crates/core/src/probe.rs#L69)
类型：C 口语化
原文：/// 把探测时限拼成人话，供 `StartFailed` 的 reason 用。
问题：「人话」是口语，且函数名 `timeout_message` 已经说明用途，注释没有增量。同词也出现在 client/frontend/src/views/DataView.vue:163（「说成人话：主控面是与控制面通不通」）。
建议：probe.rs:69 改「把探测时限拼成可直接展示的失败原因」；DataView.vue:163 改「两个平面各自的三态与灯：主控面是与控制面通不通，数据面是 VPN 通不通」。

### [P3][F14] 同一个「控制面」有四种叫法，且注释与实际界面相反

位置：[client/frontend/src/format.ts:33](../../client/frontend/src/format.ts#L33)
类型：D 术语不一致
原文：// 措辞与网络页里那两行一致：主控、节点。"控制面"是文档里的词，界面上不再出现。
问题：注释说的和代码相反——client/frontend/src 下「控制面」共 26 处，其中 15 处在界面文案里（SettingsView.vue:66、:78、:82、:84、:267，ServicesView.vue:208 等）；服务端品牌副标是「控制平台」（server/frontend/src/components/LoginView.vue:21、NavRail.vue:39），服务端 tooltip 用「控制平面」（server/frontend/src/format.ts:57），契约文档一律「控制面」。
建议：界面统一「控制面」：品牌副标「控制平台」改「控制端」，「控制平面」全部改「控制面」；若保留「主控」作短词，在 format.ts:33 写明「主控 = 控制面的界面短称」，并删掉「界面上不再出现」。

### [P3][F15] 同一个平面在 VPN / TUN / 数据面 / 节点之间摇摆

位置：[client/crates/text/lang/chinese.lang:122-124](../../client/crates/text/lang/chinese.lang#L122-L124)
类型：D 术语不一致
原文：client.text.vpn_connected = VPN 已连接（同组还有 vpn_connecting / vpn_disconnected）
问题：同一对象四处不同名：托盘叫「VPN」（本处），套约文档叫「TUN 状态」（docs/contract/client.md:124），面板注释叫「数据面」（client/frontend/src/views/DataView.vue:163），面板界面与服务端又叫「节点」（format.ts:37、server/frontend/src/format.ts:58）。托盘里的「VPN」最容易被读成另一个 VPN 产品。
建议：面向用户统一「节点」（客户端面板已用），托盘三行改「节点已连接 / 节点连接中 / 节点未连接」，并在托盘注释里写明「节点 = 数据面」；文档里统一「数据面」；若需要表达虚拟网卡本身，单独叫「网卡」。

### [P3][F16] 内核进程与被交付产物一共五种叫法

位置：[client/crates/text/lang/chinese.lang:9](../../client/crates/text/lang/chinese.lang#L9)
类型：D 术语不一致
原文：core.error.core_not_found = 未找到 EasyTier 核心程序 {0}，请修复安装
问题：同一个东西在仓库里叫 core / 内核 / 核心程序 / easytier-mini / easytier-core：本处「核心程序」，client/frontend/src/views/LogsView.vue:16 分段名「内核」而同一页 :195 写「[core] easytier-core 输出」，README.md:21 的图里节点叫 easytier-mini，契约统一叫 core，client/easytier/README.md:3 叫「精简内核」。
建议：运行时进程一律「core」，产物写「easytier-core」，mini 形态写「easytier-core（mini）」；界面分段名从「内核」改「core」（与同页 :195 一致）；删掉「核心程序」。

### [P3][F17] 数据根与数据目录混用

位置：[client/crates/text/lang/chinese.lang:54](../../client/crates/text/lang/chinese.lang#L54)
类型：D 术语不一致
原文：install.error.data_root = 解析不出数据目录（缺 {0}）
问题：同文件 :100 叫「数据根目录」、:140「创建数据根」、:141「无法锁定数据根」，契约文档（docs/contract/client.md:5、updates.md:139）一律「数据根」。用户看到错误提示会以为是另一个目录。
建议：:54 改「解析不出数据根（缺 {0}）」。

### [P3][F18] 「槽位」同时指安装槽、设备记录与发布槽位

位置：[server/frontend/src/api.ts:171](../../server/frontend/src/api.ts#L171)
类型：D 术语不一致
原文：if (code === "pubkey_in_use") return "该公钥已被另一个槽位占用";
问题：「槽位」在仓库里至少三义：安装槽 bin/alice、bin/bob（docs/contract/updates.md:7、:141），设备记录（DESIGN.md:79「槽位从创建起绑定一把 Ed25519 公钥」），发布槽位 client/launcher（updates.md:5）。界面这句里的「槽位」实指设备记录，控制台里还有「槽位」一栏显示设备身份（server/frontend/src/components/DeviceDetail.vue:289），读者分不清是哪种。
建议：安装槽固定写「安装槽」，发布槽位写「发布槽位」，设备记录写「设备」；本行改「该公钥已被另一台设备占用」，并在 DeviceDetail 的那一栏同步改成「设备身份」。

### [P3][F19] 服务清单的「组」与「分类」混用

位置：[server/text/lang/chinese.lang:40-42](../../server/text/lang/chinese.lang#L40-L42)
类型：D 术语不一致
原文：app.text.service_group_invalid = 服务清单第 {0} 组：{1} / app.text.service_category_invalid = 分类名不能为空，且不能超过 32 字符
问题：契约里这个字段叫 `category`，正文一律叫「分组」/「组」（docs/contract/server.md:101、:104、:108），而清单文案里同一概念一处叫「第 {0} 组」、一处叫「分类名」。
建议：统一「分组」，字段名保留 `category`：:41 改「组名不能为空，且不能超过 32 字符」，:42 改「组名重复」。

### [P3][F20] 「认领 / 登记 / 注册 / 绑定」四个动词指同一件事

位置：[server/frontend/src/components/NewDeviceDialog.vue:136](../../server/frontend/src/components/NewDeviceDialog.vue#L136)
类型：D 术语不一致
原文：配置由默认模板预填。槽位绑定客户端的设备公钥，它第一次认领之后从心跳取配置。
问题：同一动作在别处写作「登记」（client/frontend/src/views/SettingsView.vue:78「在控制面『新建设备』中登记下方公钥」）、「注册」（chinese.lang:271「请在控制台注册设备或重新绑定公钥」）、「绑定」（SettingsView.vue:244「已绑定到其它槽位」），本处又是「认领」（:165 同样）。用户不知道要不要做同一个动作。
建议：统一「登记」：本处改「…设备第一次登记之后从心跳取配置」，:165 改「谁持有对应私钥，谁就能登记这个设备」，chinese.lang:271 改「请在控制台登记设备或重新绑定公钥」。

### [P3][F21] 同一种「查不出来」有四种说法

位置：[client/frontend/src/format.ts:138-141](../../client/frontend/src/format.ts#L138-L141)
类型：D 术语不一致
原文：export const TOPOLOGY_UNKNOWN_TEXT = "拓扑暂不可用"; / export const TOPOLOGY_UNKNOWN_NOTE = "拓扑未知";
问题：同一事实在一页里有四种说法：整块「拓扑暂不可用」、指标格「拓扑未知」、侧栏「节点数据未知」（NavRail.vue:72）、列表「暂无节点数据。」（DataView.vue:459）。
建议：只保留两个常量并把第三种改掉：NavRail.vue:72 改「拓扑未知」并直接引用 `TOPOLOGY_UNKNOWN_TEXT`；「暂无节点数据」只在真的没有任何节点时使用。

### [P3][F22] UI 框架文档半角双引号与「」混用

位置：[.tmp/new-ui/README.md:67](../../.tmp/new-ui/README.md#L67)
类型：E 排版标点
原文：…且"按什么排"和"升还是降"是两件独立的事…
问题：全仓库文档统一用「」，本文件混用半角双引号：:67、:72（"行"）、:86-87（"服务端对齐"）、:117（"不通"）、:162（"某个颜色/边框/连线不见了"）。
建议：以上各处一律改「」。

### [P3][F23] 客户端界面两处半角冒号

位置：[client/frontend/src/client.ts:187](../../client/frontend/src/client.ts#L187)
类型：E 排版标点
原文：setActionError("重新连接失败: " + errorMessage(err));
问题：同文件 :84 是「后端调用失败：」（全角），DataView.vue:139 是「…更新失败：」（全角），只有 :187 与 DataView.vue:158（"更新失败: "）用半角冒号加空格。
建议：两处改全角「：」并删掉多余空格（「重新连接失败：」「更新失败：」）。

### [P3][F24] 语言清单同类条目的句尾标点不一致

位置：[server/text/lang/chinese.lang:10](../../server/text/lang/chinese.lang#L10)
类型：E 排版标点
原文：api.text.device_key_unusable = 这台设备的公钥不能用于凭据封装（不是曲线上的点）。请更换设备公钥。
问题：它是 62 条里唯一以「。」结尾的 api.text；client/crates/text/lang/chinese.lang:205（launcher.error 类）与 :271（engine.text 类）同样只有它们带「。」。Go 错误模板约定以正文结尾（docs/i18n.md:51），error 类更不该带句号。
建议：本行删末句号（同组其它条目都不带）；chinese.lang:205 改「没有可启动的安装槽：请执行 mesh --file <安装包> 安装客户端」，:271 改「设备公钥未获控制面授权（{0}）；请在控制台登记设备或重新绑定公钥」。

### [P3][F25] 同一份清单里的时间单位「s」与「秒」混用

位置：[client/crates/text/lang/chinese.lang:183](../../client/crates/text/lang/chinese.lang#L183)
类型：E 排版标点
原文：launcher.error.wait_exit_timeout = 进程 {0} 在 {1}s 内没有退出
问题：:183、:238、:296 用「{n}s」，:18 用「{0} 秒」、:267 用「{1} 分钟」；文档侧统一写「60 s」（带空格，如 docs/contract/client.md:80）。带单位的占位符直接出现在用户消息与日志里。
建议：面向用户的 text/notice 类统一「{n} 秒」，日志类保留「{n}s」；先定这条规则再统一改，不要逐条零散改。

### [P3][F26] 多处整屏一段，违反仓库的段落约定

位置：[server/DESIGN.md:52](../../server/DESIGN.md#L52)
类型：E 排版标点
原文：设备协议按层切开：`api` 只做解码、认证（签名、时间窗、nonce）、错误映射与响应编码；`app` 提供心跳入口…
问题：这一段落 8 行，server/DESIGN.md:138 与 :140 各 10 行，client/MODULES.md:196 9 行（都是单段）。AGENTS.md:181-182 要求「单段控制在三四行以内」；这些段落恰恰是全仓库信息密度最高的地方，读者只能整段吞。
建议：按「机制 / 判据 / 代价」三分拆段，或段首先写一句加粗结论再换行（DESIGN.md 已有这种写法）；不改内容，只切段落。

### [P3][F27] UI 框架文档混入改造历史，与自述的「只记录当前设计」矛盾

位置：[.tmp/new-ui/README.md:82](../../.tmp/new-ui/README.md#L82)
类型：F 结构
原文：客户端原先的两个 `<table>`（节点、服务）已全部替换为行列表。
问题：同文件 :3 写「本文只记录**当前设计**」，但 :82、:103（「字号从两端的 9 个与 5 个不同档位收敛到 5 档…全部消失」）、:131-145（「客户端改动清单」）、:147-154（「服务端对齐（已实施）」）都是改造记录。读者无法判断哪一段是规范、哪一段是过程。
建议：删掉 :82、:103 与「客户端改动清单」整节；「服务端对齐」改写成当前状态（「服务端 `styles/` 与客户端逐字一致，服务端差异只写在 `style.css`，见 3. 令牌」）。

### [P3][F28] 待办文件里留着时间性叙述

位置：[PENDING.md:15](../../PENDING.md#L15)
类型：F 结构
原文：本轮上游没动 RPC 定义，签发通道不受影响。
问题：PENDING 只放「已决定、尚未实施」的事（AGENTS.md:185-187），「本轮」读完即过时，且它描述的是上一轮的事实而不是要做的事。
建议：删掉这句；若仍需背景，改成状态事实：「镜像里的 `easytier-cli` 仍是 v2.7.1；上游 RPC 定义未变，签发通道不受影响。」

### [P3][F29] 签发通道的同一套说明散落在四个文件

位置：[server/README.md:27-38](../../server/README.md#L27-L38)
类型：F 结构
原文：签发通道要两头对齐——清单里 `ET_RPC_SOCKET=/run/mesh/rpc.sock` 加一个 `/run/mesh` 的 hostPath 挂载…
问题：同一套 `mesh-rpc.socket` + `systemd-socket-proxyd` + hostPath 的说明在 server/README.md:27-38、server/DESIGN.md:176、docs/security.md:34、DESIGN.md:55-56 各写一遍，措辞与细节不同（权限、桥接方式、hostPath 只读），改一处必漏三处。
建议：定一处为权威（建议 server/DESIGN.md 第 7 节），其余三处各留一句结论 + 链接，例如「签发的进程内细节见 [server/DESIGN.md](server/DESIGN.md)『种子 RPC 与凭据签发』」。

### [P3][F30] 控制台页面副标题写死了内网环境名

位置：[server/frontend/src/components/DevicesView.vue:595](../../server/frontend/src/components/DevicesView.vue#L595)
类型：G 界面文案
原文：`<div class="page-sub">test-net · 心跳与 mesh 可达分开判定</div>`
问题：把内网名 `test-net` 写进界面副标题（AGENTS.md:69 才定义了这个名字），换环境即错；副标题也没回答「本页是做什么的」。
建议：改成「心跳与 mesh 可达分开判定」；环境名不上界面，若确实需要就取控制面返回的网段。

### [P3][F31] 「无法在种子上撤销，请在种子上撤销」自相矛盾

位置：[server/text/lang/chinese.lang:9](../../server/text/lang/chinese.lang#L9)
类型：G 界面文案
原文：未配置凭据签发通道（ET_CLI），无法在种子上撤销；请在种子上手工撤销这些凭据
问题：前半句说不能撤销，后半句让用户撤销；主语缺失，读者不知道「做不到」的是控制面还是人。英文版同样（server/text/lang/english.lang:10）。
建议：「未配置凭据签发通道（ET_CLI），控制面无法撤销凭据；请在种子上手工撤销这些凭据。」英文同步改。

### [P3][F32] 平台不匹配的错误文案用户无法照做

位置：[client/crates/text/lang/chinese.lang:59](../../client/crates/text/lang/chinese.lang#L59)
类型：G 界面文案
原文：install.error.unsupported_platform = 未支持的目标平台：平台标识必须与发布包的 GOOS/GOARCH 槽位一致
问题：「未支持」不是中文搭配；后半句是内部实现说明（读者不知道 GOOS/GOARCH 槽位指什么、也不知道该换哪个包），且这条是 error 类却用冒号接了一句解释，没有动作。
建议：「当前平台不受支持：这个安装包是给 {0} 的。」——把期望平台作为占位符传入；拿不到平台时写「当前平台不受支持，请使用与系统匹配的安装包」。

### [P3][F33] 控制台提示里出现仓库路径与本机出包脚本

位置：[server/frontend/src/components/UpdatesView.vue:285](../../server/frontend/src/components/UpdatesView.vue#L285)
类型：G 界面文案
原文：用 server/tools/signpkg 签出，服务端会重新下载同一份文件再对一遍。
问题：控制台是浏览器页面，读者拿不到仓库相对路径；`build/` 还只留本机、不入库（AGENTS.md:21）。同文件 :349-350 又写了「（build/publish.ps1 会自动签）」。实现细节进了界面，且两处说法不一（谁是签名来源）。
建议：界面只写「用发布私钥签出 MESH3 签名，服务端会重新下载同一份文件再对一遍」；命令与脚本引用收进 build/README.md，界面最多加一句「详见出包文档」。

### [P3][F34] 「它第一次认领之后」指代不明

位置：[server/frontend/src/components/NewDeviceDialog.vue:136](../../server/frontend/src/components/NewDeviceDialog.vue#L136)
类型：G 界面文案
原文：配置由默认模板预填。槽位绑定客户端的设备公钥，它第一次认领之后从心跳取配置。
问题：「它」有三个候选（配置 / 槽位 / 公钥）；后半句也没有主语，读者不知道谁去取配置。开关量的文案（:165「谁持有对应私钥，谁就来认领这个槽位」）反而更清楚。
建议：「配置由默认模板预填。设备绑定到这把公钥；设备第一次登记后从心跳取配置。」

### [P3][F35] 运行时错误里带尖括号占位符，用户照抄会失败

位置：[client/crates/text/lang/chinese.lang:205](../../client/crates/text/lang/chinese.lang#L205)
类型：G 界面文案
原文：launcher.error.no_slot = 没有可启动的安装槽。请执行 mesh --file <安装包> 安装客户端。
问题：这是用户会直接看到的错误，`<安装包>` 不是可执行命令；同一条信息里也没说包从哪来（发布页只有已入网设备下得到，见 AGENTS.md:146-147）。
建议：「没有可启动的安装槽：用 mesh --file <安装包路径> 装一个，包从发布页下载；未入网的设备只能手工拷过去。」

### [P3][F36] 两条注释的断言与实际代码相反

位置：[client/frontend/src/format.ts:33](../../client/frontend/src/format.ts#L33)
类型：H 注释
原文：// 措辞与网络页里那两行一致：主控、节点。"控制面"是文档里的词，界面上不再出现。 / // 托盘那两行与面板共用这一套词，同一个事实在两处不能有两种说法。（:6）
问题：界面上「控制面」出现 15 次（F14 已列），托盘用「Mesh 已连接 / VPN 已连接」（chinese.lang:119-124），与面板的「主控 / 节点」不是一套词。两条注释都在声明一个不成立的约束，后续修改会照着它们走错。
建议：:6 改「托盘那两行取自同一份判定（format.ts）；措辞需与面板同步」；:33 删掉「界面上不再出现」，按 F14 的结论改成真实约定（「界面短称：主控 / 节点，其余处仍用文档术语控制面」）。

### [P3][F37] 三处注释仍在讲「以前怎样」

位置：[client/frontend/src/views/RuntimeView.vue:7-9](../../client/frontend/src/views/RuntimeView.vue#L7-L9)
类型：H 注释
原文：// 只读板块：…原先是网络页右栏的「网络 / 身份 / 运行」三节，现在拆成四张常驻卡…
问题：同类叙述另有两处：client/crates/client/src/cli.rs:197-198（「注册令牌整套删掉了…旧脚本不该以为它还在生效」）、client/crates/core/src/thread.rs:401（「不再空等满 grace——旧实现每次停 core 固定多等 5 秒」）。注释应当解释现在的行为，读者不需要已删除的实现。
建议：RuntimeView 删「原先/现在」，直接写「本页四张常驻卡…」；cli.rs 改「`--token` 是明确的参数错误，不是未知参数」；thread.rs 改「软停失败立即强杀，不再等满 grace」。

### [P3][F38] 大量注释以不入库的旧 Go 客户端为依据

位置：[client/crates/core/src/process.rs:3](../../client/crates/core/src/process.rs#L3)
类型：H 注释
原文：//! 对应 Go 的 `coreproc/{platform_windows,platform_other,job_windows,job_other}.go`。
问题：同类说法分布在 core（process.rs:3、:49、lib.rs:3、:80、probe.rs:3）、state（lib.rs:5）、engine（lib.rs:3）、remote（lib.rs:3）、install（signing.rs:4）、client（cli.rs:3）等，而 `.client-prototype/` 不入库（AGENTS.md:194），读者无法核对；这个说法也不解释「为什么」。只有 panel crate 在文件头注明了参照物（client/crates/panel/src/lib.rs:3、router.rs:1），是上一轮审查补的。
建议：两种改法择一——各 crate 文件头补一句与 panel 相同的说明；或把「与 Go 一致」换成行为描述，如 core/lib.rs:80 改「core 已就绪的判据：RPC 可达且本机已拿到 IPv4 地址」。

### [P3][F39] 测试注释中英混排

位置：[server/api/api_test.go:327](../../server/api/api_test.go#L327)
类型：H 注释
原文：// provisionDevice creates a slot bound to a fresh key pair through the admin API // and returns the identity its heartbeats use. 新槽位在第一次心跳之前是 offline，
问题：一句话一半英文一半中文，同文件其余注释以中文为主。
建议：统一中文：「provisionDevice 通过管理面建一个绑定新密钥对的设备，并返回它心跳时使用的身份。新设备在第一次心跳之前是 offline，所以这里不替它发心跳。」

## 偏好项

以下不构成缺陷，供用户裁量：

1. **设计文档里的演进叙述。** DESIGN.md:83-92（「早先有两层：一张一次性令牌……缩到一把公钥之后……」）与 AGENTS.md:181「文档只描述当前实现」冲突；但 AGENTS.md:13 又定义 DESIGN.md 收「为什么这么做、放弃了什么」。建议给这类内容固定小节名（如「已放弃的替代方案」），既满足规范也保留取舍记录。
2. **两端整机状态词各自一套。** 客户端：已连接 / 主控已连接 / 仅节点可达 / 离线 / 连接中；服务端：完全连通 / 部分连通 / 连通未知 / 离线。.tmp/new-ui/README.md 只写了客户端一套。若要真正「两端同一套骨架」，需要先定一套词；属产品决策。
3. **加粗引导语是否算约定。** DESIGN.md 与 README 里大量用「**下发的是密文。**」这种段首加粗结论，AGENTS.md 未规定。建议要么写进约定（一段一结论），要么统一按普通段落处理。
4. **文档标题编号。** 根 DESIGN.md 不编号，client/DESIGN.md 与 server/DESIGN.md 用「## 1.」。保留编号有利于「见第 5 节」这类引用，可不改，但建议在 AGENTS.md 里写明单侧设计文档用编号、跨端文档不用。
5. **client/docs 与 server/docs 的句长明显短于 DESIGN.md。** 如果目标是学术体短句，建议把 DESIGN.md 一起收紧；否则两级文档读起来像两个人写的。
6. **服务端两套连通说明。** server/frontend/src/format.ts:36-39 的 connectionText（完全连通/部分连通/连通未知）与 DeviceRow.vue:26 的 tooltip（控制平面：在线 / VPN：通）说的是同一件事，可只留 tooltip 那套细的。
7. **「手机访问是伪需求」。** .tmp/new-ui/README.md:13 是主观判断，若想留下依据可改「客户端只在运行它的机器上打开（回环地址），不规划手机访问」。

## 未覆盖

- client/crates/**/*.rs 与 server/**/*.go 未逐文件通读：注释是按「演进叙述、口语词、旧实现参照」三类正则扫描 + 定点阅读抽查的；测试文件注释只抽样。
- client/frontend/src 的 23 个含中文文件、server/frontend/src 的 30 个含中文文件按中文串清单通读，但未逐字读完全部模板结构与样式注释；长 CSS 注释只抽样。
- client/crates/text/lang/english.lang 只在抽样 30 条 + 全量键集/占位符自动比对层面审过，未逐句做英文润色审查；server/text/lang/english.lang 只对照中文条目抽查。
- client/easytier/mini.patch 只读了头部 40 行（按任务要求轻看）。
- .client-prototype/、.mock/、code-reviews/、node_modules/、target/、dist/、.cache/、.tmp/ 下除 new-ui 外内容按范围排除。
- 文档内 PNG 截图（server/docs/*.png、.tmp/new-ui/*.png）与任何渲染出的 SVG 未审。
- 未跑构建、未跑测试（本轮的 A 类结论全部由「读代码 + 读配置」直接取得证据；键集与占位符比对是用一次性脚本做的，未留存）。
