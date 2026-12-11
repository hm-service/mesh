# mesh-server 设计

单文件静态二进制，控制面全部状态都在 `DATA_DIR`；前端构建产物用 `go:embed` 打进二进制。
HTTP 契约以 [`../docs/`](../docs/) 为准；本文件只描述服务端这一侧的实现、部署与取舍，
跨两端的取舍见 [`../DESIGN.md`](../DESIGN.md)。

## 1. 部署

- 部署：seed-ali 上的 k3s，一个 `Deployment` 加一个 `Service`；线上清单在主机 `/home/admin/kubes/k8s.mesh-server.yaml`，改完 `sudo kubectl apply -f` 生效，`Recreate` 策略配合 RWO 卷。`AUTH_TOKEN`、`SESSION_SIGNING_KEY`、`READYZ_TOKEN` 只出现在 `Secret` 里（不入库）。镜像由 CI 构建后同时推 GHCR 与阿里云 ACR，部署清单按 ACR 的 manifest digest 固定版本，`imagePullPolicy: IfNotPresent`；
- 从源码出镜像用 `Dockerfile`（多阶段，`<版本日期>` 与 `latest` 两个标签，`linux/amd64` + `linux/arm64`，同一次构建推两个仓库；最后一个阶段带进 `easytier-cli`，见第 7 节）；
- 容器只跑一个二进制，以非 root（`65532:65532`）运行，根文件系统只读、capabilities 全丢，唯一可写路径是 `DATA_DIR`（默认 `/data`）；
- 卷属主不由 kubelet 的 `fsGroup` 改：pod 的 `fix-data-perms` initContainer（busybox，只带 `CHOWN` 与 `DAC_OVERRIDE`）启动前 `chown -R 65532:65532 /data`，`/data` 因此保持 0700、属主是运行用户；pod 只加 `supplementalGroups: [1000]`，容器靠宿主 `admin`（gid 1000）的组权限读签发 socket；
- 应用不做 TLS，反向代理负责终止 TLS、限速与域名；应用的监听地址只来自 `HOST`/`PORT`，客户端地址只在请求来自 `TRUSTED_PROXIES` 内的反代时采信 `X-Forwarded-For`/`X-Real-IP`；
- 探针：`/livez` 恒 200；`/readyz` 校验 `DATA_DIR` 权限（0700）并往 SQLite 写删 `__probe` 表，失败返回 503；`READYZ_TOKEN` 为空时不做鉴权，但探针会写 `__probe` 表，部署里必须设置，否则谁都能触发写入。
- 日志：slog 的 JSON 行写 stdout，由容器运行时收走；进程内另留最近 `1024` 行供管理面板读取（`GET /api/admin/logs`），重启即清空。

## 2. 页面

`/admin` 是唯一的控制台入口（`/` 302 过去），前端是 `frontend/` 的 Vue 3 + Vite 工程，构建产物 `frontend/dist` 被 `web.go` 嵌入。

设计变量集中在 `frontend/src/styles/tokens.css`（客户端同名文件的逐字镜像），服务端独有的规则写在 `frontend/src/style.css`；不引入组件库。

设备页每 5 秒轮询一次；模板与更新页在进入时加载。

| 页面 | 内容 |
| --- | --- |
| 设备 | 按分组排的表：名称与主机名、mesh 地址、在线状态、配置是否同步、客户端版本、最后在线；行内拖拽排序与改分组。详情抽屉里编辑配置（含「重置为模板」）、轮换凭据、换钥匙、撤销设备 |
| 默认模板 | 当前生效的默认 EasyTier 模板（`DATA_DIR/peer.default.toml`，缺失或空白时展示内置模板）；保存写回该文件 |
| 客户端更新 | 按平台分启动器与客户端包两个槽位用外部地址发布，各自展示版本、摘要与地址；客户端包的版本号从包内 `version.json` 读出，不在表单里填；该槽位另有「自动安装」复选框，列表行显示该平台当前是自动还是手动 |

鉴权只有 `AUTH_TOKEN` 一种形态：登录页提交它，换回一个 30 天的无状态 Bearer 凭证；没有跳过登录的开关。

## 3. 接口

`/api/` 下只有三个入口：`/api/auth`（特例）、`/api/v1/`（设备公开）、`/api/admin/`（管理面）。

| 方法 | 路径 | 认证 |
| --- | --- | --- |
| POST | `/api/auth` | 无 |
| POST | `/api/v1/heartbeat` | 设备签名（在请求体里） |
| GET/PUT | `/api/admin/template` | Bearer |
| GET/POST | `/api/admin/devices` | Bearer |
| GET/PUT/DELETE | `/api/admin/devices/{id}` | Bearer |
| POST | `/api/admin/devices/{id}/pubkey` | Bearer |
| POST | `/api/admin/devices/{id}/credential` | Bearer |
| DELETE | `/api/admin/devices/{id}/credential` | Bearer |
| PUT | `/api/admin/devices/{id}/group` | Bearer |
| PUT | `/api/admin/layout` | Bearer |
| GET/POST | `/api/admin/groups` | Bearer |
| PUT/DELETE | `/api/admin/groups/{id}` | Bearer |
| GET/PUT | `/api/admin/releases` | Bearer |
| DELETE | `/api/admin/releases/{platform...}`（`?slot=launcher` 只清启动器槽位） | Bearer |

请求与响应的字段、状态码、错误码见 [`../docs/contract/admin-api.md`](../docs/contract/admin-api.md)；本文不重复。

设备协议按层切开：`api` 只做解码、认证（签名、时间窗、nonce）、错误映射与响应编码；`app` 提供心跳入口，在设备锁内复核当前绑定、把这次请求的观测值合并成一次条件写入，再按写出来的那一行规划响应与凭据步骤。

同一心跳的观测值、配置与更新下发、凭据决定因此属于同一个绑定：换绑、删除与另一次心跳只能排在它之前或之后，看不到「观测已写、响应来自旧绑定」的中间态。

默认模板与发布槽位也按存储切开——模板只有 `/api/admin/template` 一个读写入口，发布请求只带工件。

发布路径按职责分层：模板文件留在 `app`；工件验证是一个独立包（`app/publish`：受限下载，以及对实际字节的版本、摘要、签名与清单成员校验），入参是地址与签名，出参是版本与摘要，不带数据库类型；发布事务只在 `app.Publish` 里编排。`api` 把请求 context 交给发布入口，下载、解压与写库共用同一生命周期，验证完成才落库；验证的资源额度也归 `publish.Verifier`（`Reserve`），一次发布占一份，超限给可重试的容量状态。

## 4. 数据

`DATA_DIR` 是唯一状态源：

```
DATA_DIR/
  mesh.db              SQLite（WAL、synchronous=FULL）
  mesh.db-wal / -shm
  peer.default.toml    默认 EasyTier 模板，唯一事实来源（0600；不存在时用内置模板）
```

除这几样之外不读写任何文件。

表结构（`db/db.go` 是唯一的 SQL 位置；每张表都有与业务无关的自增主键。下面只示意结构，逐字比对与重建脚本都以该处的声明原文为准）：

```sql
CREATE TABLE device (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    public_id        TEXT NOT NULL UNIQUE,   -- 内部短 id d_xxxxxx，管理页与路由用
    name             TEXT NOT NULL DEFAULT '',
    hostname         TEXT NOT NULL DEFAULT '',
    pubkey           TEXT NOT NULL
        CHECK (pubkey <> ''),                  -- base64(ed25519 公钥)：槽位认的钥匙，非空且唯一
    config_toml      TEXT NOT NULL DEFAULT '',
    config_hash      TEXT NOT NULL DEFAULT '', -- 心跳比对用
    created_at       INTEGER NOT NULL DEFAULT 0,
    last_seen_at     INTEGER NOT NULL DEFAULT 0,
    last_ip          TEXT NOT NULL DEFAULT '',
    last_config_hash TEXT NOT NULL DEFAULT '', -- 最近一次心跳上报
    last_app_version TEXT NOT NULL DEFAULT '', -- 最近一次心跳上报的版本号
    last_platform    TEXT NOT NULL DEFAULT '', -- 最近一次心跳上报的 GOOS/GOARCH
    group_id         INTEGER NOT NULL DEFAULT 0, -- 0 表示未分组
    position         INTEGER NOT NULL DEFAULT 0, -- 组内排序，0 起
    auto_update      INTEGER                    -- 设备级自动更新覆盖：NULL 跟随发布包，0 手动，1 自动
);
CREATE UNIQUE INDEX device_pubkey ON device (pubkey);

CREATE TABLE device_group (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    name     TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE release (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    platform    TEXT NOT NULL,                    -- GOOS/GOARCH
    slot        TEXT NOT NULL CHECK (slot IN ('client', 'launcher')),
    version     TEXT NOT NULL DEFAULT '',         -- 客户端包取自包内 version.json；启动器取自二进制里的 MESHVERSION 标记
    url         TEXT NOT NULL DEFAULT '',
    sha256      TEXT NOT NULL DEFAULT '',         -- 下载字节的完整摘要，客户端校验下载
    signature   TEXT NOT NULL
        CHECK (signature <> ''),                   -- 发布签名：没签过的包不上架
    notes       TEXT NOT NULL DEFAULT '',         -- 只属于客户端包行
    auto_update BOOLEAN NOT NULL DEFAULT 0,       -- 只属于客户端包行
    CHECK (slot = 'client' OR (notes = '' AND auto_update = 0))
);
CREATE UNIQUE INDEX release_slot ON release (platform, slot);

CREATE TABLE credential (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    credential_id    TEXT NOT NULL UNIQUE,         -- 种子上的标识（uuid4），撤销与续期用
    device_public_id TEXT NOT NULL DEFAULT '',     -- 所属设备的 public_id
    state            TEXT NOT NULL
        CHECK (state IN ('pending', 'issued', 'revoking')),  -- pending 意图行、issued 已签发、revoking 待撤销
    expires_at       INTEGER NOT NULL,              -- 意图行是它自己的寿命，已签发行是凭据到期时间
    created_at       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX credential_device ON credential (device_public_id);
```

`device.auto_update` 是设备级的自动更新覆盖：`NULL` 跟随发布包（默认），`0` 强制手动确认，`1` 强制自动安装。生效值由 `app.EffectiveAutoUpdate` 算出，只出现在心跳的 `appUpdate.autoUpdate` 里——客户端看到的永远是一个布尔值，不知道覆盖发生在哪一层。

`release` 一行是一个已发布的槽位：客户端包与启动器各占一行，按 `(platform, slot)` 唯一，发布即插入或覆盖这一行，清空即删除这一行。槽位是否发布因此只剩一个判据——行在不在——不再有「列全为空串」的第三态，也不再有需要有人维持的「至少一个槽位」不变量。`auto_update` 与 `notes` 只属于客户端包行，表上的 `CHECK` 让「启动器行带备注」插不进去，写入端因此不必记住这条规则。一次发布请求里的两个槽位在同一个事务里写两行（`db.PublishSlots`），任一槽位校验或下载失败则两行都不写。

`device.pubkey` 与 `release.signature` 都是 `NOT NULL` 加 `CHECK (<> '')`：前者是槽位的身份，后者是客户端与启动器唯一的验签依据，空串不是这两种东西的第三种状态。把它们挡在表上之后，「没有钥匙的槽位」与「没签名的发布」在库里不存在，心跳与启动里那两处「按未发布处理」的判断随之删除。

`credential` 一行是一张签发出去的凭据：`credential_id` 是种子上的标识，`device_public_id` 指向设备，**不存私钥**——私钥只在签发那一次的心跳响应里出现。设备上报的 id 与最新一行一致时，其余行连同种子上的凭据一起撤销；删除设备时先撤销全部凭据再删记录（签发通道未配置时见第 9 节的 `ET_CLI`）。未确认凭据的密文只在内存里留一份，确认、撤销、删除、换钥匙与超限清理都会释放它，最多被重发一次。

`state` 把「还没签完」「已签发」与「待撤销」分成三种数据而不是让 `expires_at` 兼任哨兵：三种行的 `expires_at` 都是「过了这个时刻就失效」，差别只在它由谁给。意图行的寿命是 `10 分钟`，过了就撤销并删行。`revoking` 是撤销意图：它在让种子撤销之前落下，此后这一行既不是最新一张、也不重发；种子已确认撤销而本地删除失败时记录停在这里，下一次撤销与删除都会重试它，「外部已失效」因此不会退回成设备的有效凭据。`LatestCredential` 与重发只认 `issued`。

一台设备的凭据行数上限是 `5`，意图行与已签发行一起计数：新增一张之前先把总行数清到 `4`。可撤销的只有已经失效的行（待撤销、过期意图、到期旧签发）与「设备报了没在用」的旧签发，且只取够用的数量、从最旧的开始；未到期的意图行、最新一张、设备正在用的那张，以及没有设备侧证据说明已失效的旧签发都要留着，行数因此降不下来时就拒绝签发（`ErrCredentialBudget`，管理面回答 `409 credential_budget`）。管理端轮换没有设备报告，所以它不能靠撤销旧凭据腾位子。

表结构只在 `db/db.go` 的 `schema` 里声明一次，没有第二份列清单；语句内的注释会随文本进入比对，说明因此写在语句之外。

启动按库的状态分两种语义：文件不存在或库里没有任何对象时按声明建表；已有对象则只核对，不执行 `CREATE`，缺表、缺索引都不会被补建。

核对逐字比对声明对象与实际对象的 `sqlite_master.sql`——表的列、顺序、默认值、`UNIQUE` 与 `CHECK` 都在同一段文本里，唯一索引同理，逐字一致才通过；不一致时报出表名与第一处不同的行，控制面不会自动改库。

声明没有外键，`WAL` 与同步级别是每次打开时的连接设置，因此没有额外的 pragma 事实参与核对。

声明之外只允许两类对象：`/readyz` 写入的 `__probe` 表，与只影响查询的普通（非唯一）索引。

`__probe` 不在声明里（从没跑过就绪检查的库没有它），但它的定义要核对：`/readyz` 建表用的语句与核对用的原文只差 `IF NOT EXISTS`（SQLite 存定义时会去掉这几个字），两者不一致时启动失败。

内部的 `sqlite_` 前缀按字面匹配，名字只是长得像的用户对象仍按未声明对象处理。额外的表、视图、触发器与唯一索引都按差异处理。

改结构只有一条路：按声明重建表（见下）；管理员调整数据不进启动路径。

收紧 `NOT NULL` 与 `CHECK` 这类写进 `CREATE TABLE` 的约束时，SQLite 没有对应的 `ALTER`，只能重建表。重建脚本由 `go run ./tools/schemadump -rebuild device,release -o ../build/rebuild-device-release.sql` 从同一份声明生成（`build/` 不入库）：旧表改名让开，按声明建新表，逐列点名复制，删旧表，再把声明的索引建回去，最后逐条比对库里存的定义与声明；整个过程在一个事务里，任何一行的旧值不满足新约束就整体回滚——不修补数据，那一行的去留由运维决定。列按声明顺序点名，`device.runtime` 在旧文件里排在表尾也不会错位。

一个事务只把语句分组，它不会阻止执行器在出错后走到 `COMMIT`：Sqlite3 CLI 默认在失败语句之后继续执行。脚本因此自己带上 `.bail on`——CLI 停在第一条失败语句上退出，未提交的事务随连接关闭回滚；末尾那条比对只在结构与声明逐字一致时通过，所以 `COMMIT` 只在全部结构调整、复制与索引恢复都成功之后发生。

声明改动后必须重新生成脚本。线上库由旧声明建出，收紧后 `Open` 的核对会拒绝它，部署前先停服跑脚本，否则控制面起不来。`credential` 是唯一可以整表重建的：它记录的是「哪张凭据还该撤销」，丢了之后设备各自在下一轮心跳补签一张，设备表与发布记录都不受影响。

`config_hash` 只在创建设备或改写配置时由 `core.Hash`（即 `sha256(toml)` 前 16 位）算出并落库，启动不做任何数据修补。摘要算法若变化，存量行需要手工重算，否则设备会一直 `stale`，每轮心跳都被重发配置。

管理端改配置是一次单语句事务写（`db.UpdateConfig` 只写名称、配置原文、摘要与设备级自动更新覆盖），心跳的「写观测值 + 取快照」也在同一个事务里完成：两者并发只会出现「这次心跳带的是旧配置、下一轮收敛」，不会拼出观测值与配置正文不同源的响应。管理端写入因此不进设备锁；身份与观测值不在配置写入的列范围内，换钥匙由 `db.Rebind` 单独负责并清空观测。

## 5. 默认模板

新建设备对话框里的默认配置来自 `DATA_DIR/peer.default.toml`；该文件不存在或全为空白时用编进二进制的 `builtin/peer.default.toml`。模板只在新建或改写设备配置时被复制一次，之后每台设备各自持有自己的 `config.toml` 原文，改模板不影响已建成的设备。

模板里没有 `network_secret`，也没有任何别的密钥：从它建出来的设备一律是凭据节点，身份来自控制面签发的 `config/credential.json`（`ET_CREDENTIAL`）。首次启动还没有凭据时 core 先不起，心跳不依赖 core，下一轮就把凭据发下来。四台种子是正式节点，配置里带 `network_secret`，用 `config/secure.key` 的固定私钥走 `--secure-mode`；它们的配置单独维护，不从模板复制。模板因此可以进仓库、编进二进制——它不含需要保密的材料。

模板的内容怎么被 core 解释（`[secure_mode]`、`[[peer]]`、`dhcp` 的写法与理由）见 [../client/DESIGN.md](../client/DESIGN.md)「配置内容」。

## 6. 模板占位符

默认模板里可以写 `{{ KEY }}` 形式的占位符，目前只有 `{{ IP }}`。识别与替换只发生在管理面板里：控制面把模板原文存下来、原样发给前端，前端解析出占位符、填好之后把裸配置提交回来。后端不解析占位符，也不理解地址格式。

这样分是因为控制面存的是不透明文本，不解释其语义。让后端校验「这个地址有没有被占用」，就得先让它知道 `/24` 怎么归一、`ipv4` 可能是数组、哪几种写法指向同一个主机地址——EasyTier 的配置知识又回到控制面，而这正是要解耦掉的部分。

`{{ IP }}` 注入的是完整 CIDR（`10.126.126.4/24`）而不是裸地址：模板写 `ipv4 = "{{ IP }}"`，占位符的值就是表单里那一栏的原文。前缀长度因此留在模板与表单两侧，占位符机制退化成纯字符串替换。

新建时那一栏的默认值由前端从设备列表算出来：取现有设备里最小地址所在的 `/24`，从它往后找第一个空闲主机地址；一台设备都没有时用 `10.126.126.1`。地址冲突只提示、不阻断——同一个 IP 在多网卡、迁移期新旧设备并存、临时排查时都可能是故意的，控制面没有立场判它是错的。

代价是绕过面板直接调 API 不做任何模板处理：提交带 `{{ IP }}` 的配置会被原样存下去，那台设备起不来。接受这个代价，因为 API 只有管理员在用，而把校验挪回后端会把上面那些配置知识一起带回来。

## 7. 种子 RPC 与凭据签发

本节是签发通道（`mesh-rpc.socket`、`systemd-socket-proxyd`、hostPath 与 `ET_RPC_SOCKET`）的权威说明；其余文档只留结论并链接本节。

ET 的 management RPC 是自研协议（protobuf + 分片 + 压缩 + 事务），不是 gRPC，没有现成的客户端库。控制面用 `easytier-cli -o json` 子进程调用，解析固定字段。镜像里的 `easytier-cli` 必须与种子上的 `easytier-core` 同一发布次版本（`Dockerfile` 的 `EASYTIER_VERSION` 固定它）：签发与撤销的参数名、JSON 字段都随版本变化。

RPC 能签发凭据，等价于 `network_secret`，所以只绑在种子回环（`127.0.0.1:15888`）。容器有自己的网络命名空间，够不到宿主回环，所以宿主用 `mesh-rpc.socket` 监听 `/run/mesh/rpc.sock`（`SocketMode=0660`、owner/group 为 `admin`：容器非 root，靠 pod 的补充组 gid 1000 拿到组读写），`systemd-socket-proxyd` 把连接转给 `127.0.0.1:15888`；清单用 hostPath 只读挂进容器，控制面再把 socket 桥成 `127.0.0.1` 的临时端口供 `easytier-cli -p` 使用（它只认 `ip:port`，见第 9 节 `ET_RPC_SOCKET`）。

桥在启动时只 `Stat` 一次 socket，真正连它发生在每次签发：权限不对不会让控制面起不来，只会让签发在运行期失败（应答 500）。改 socket 权限或容器用户后必须做一次真实签发验证，不能只看 `/readyz`。

签发权因此从「网络可达」变成两道闸：宿主上的 socket 文件权限，加上「能进这个容器的网络命名空间」——控制面把 socket 桥成回环端口交给 `easytier-cli`，容器内任何进程都能连那个端口。`MESH_RPC_WHITELIST` 是同一目的的可选收窄手段，当前部署没有用。

ET 自己的 `credential_file` 里存了每张凭据的私钥，它是全网凭据的唯一副本：丢了就得全量重签，部署时要一并备份。

## 8. 安全模型

| 面 | 机制 |
| --- | --- |
| 管理面 | `AUTH_TOKEN` 的 Argon2id（m=19456、t=2、p=1）哈希 + 无状态 Bearer（HMAC-SHA256、30 天、`SESSION_SIGNING_KEY`）；登录响应有 1s + rand(0..200ms) 的下限时长（`api` 包内常量，不提供关闭开关） |
| 设备面 | Ed25519 请求签名（`MESH2` 开头共十行）+ 300 秒时间窗 + nonce 重放缓存；普通节点在 mesh 里的身份是种子签发的凭据，控制面只留 `credential_id` 与到期时间 |
| 设备身份 | 槽位从创建起绑定一把 Ed25519 公钥（新建时必填）；设备面只有心跳，请求体与签名原文都带这把公钥，控制面按公钥找槽位。没有可传递的共享秘密，因此也没有过期与一次性语义 |
| 换钥匙 | `POST /api/admin/devices/{id}/pubkey`：目标公钥在归属锁内确认空闲并保持到提交，之后撤销该槽位名下全部凭据、写入新公钥、清空主机名与观测字段（在线状态从「从未连接」重新开始）。旧钥匙的签名立即失效；撤销失败就不换。机器重装或私钥丢失之后走这一条 |
| 发布包 | 客户端包：版本号取自包内 `version.json`（必须与 `YYYY.MM.DD-N` 一致），发布时连包一起校验；`app_sha256`（完整）用于下载后校验；启动器：只有完整摘要（`sha256`），由客户端自己比对 |
| 发布签名 | 两个槽位各带一份 Ed25519 签名，原文是 `MESH3`、槽位、平台、版本、摘要五行。私钥由发布流水线持有（CI secret），公钥编进两端二进制；控制面在下载并算完摘要之后验签，不过就 `400` 且不写槽位。签名动作发生在 CI，控制面只验证：这一环只让坏包在发布时失败，信任锚在客户端 |
| 发布下载 | 服务端下载发布地址时拒绝回环、私网、链路本地、组播与未指定地址（`net.Dialer.Control` 逐个连接校验），最多 5 次重定向且每一跳重新校验，不走代理；下载、解压与写库共用发布请求的 context（事务按 `ctx` 取得并执行），取消即中止且不落库；已返回的提交是生效边界 |
| 客户端地址 | 只有 `TRUSTED_PROXIES` 内的对端才能用 `X-Forwarded-For` / `X-Real-IP`，默认不信任任何来源 |
| 输入 | JSON 请求体 1MiB 上限，心跳专用 16KiB 上限（心跳并发 255，1MiB 的默认值会让缓冲超过容器内存上限），发布的更新包 200MB 上限，设备数 200 上限，`platform` 的 GOOS/GOARCH 白名单 |
| 响应头 | `X-Content-Type-Options`、`Referrer-Policy`、`X-Frame-Options`、严格 `Content-Security-Policy` |
| 并发 | `/api/auth`、管理面 `/api/admin/*`、心跳 `/api/v1/heartbeat`、静态资源、`/readyz` 各自独立信号量（心跳不与管理面挤占：全网每台设备每 30 秒一轮，共用一道闸时几次慢管理请求就能让全网心跳 503）；Argon2id 并发上限 4；工件验证另有自己的额度（一次发布占一份，同时只验一份：单次验证的峰值内存——解码器窗口与内存上限各 32MiB、启动器整文件 32MiB——就已经占掉容器 256Mi 的一半），超限回答 `503 busy` 与 `Retry-After` |
| 超时 | 连接读请求头 10 秒、读整个请求 15 秒、空闲 60 秒；发布包下载 60 秒 |

## 9. 环境变量与 Secrets

| 变量 | 必填 | 默认 | 说明 |
| --- | --- | --- | --- |
| `TZ` | 否 | Asia/Shanghai | 日志与时间格式化时区，非法值拒绝启动 |
| `HOST` | 否 | 0.0.0.0 | 与 `PORT` 一起决定监听地址 |
| `PORT` | 否 | `8080` | 与 `HOST` 一起决定监听地址；未设置时用 `8080` |
| `ADMIN_PORT` | 否 | 空 | 显式给出才把管理面拆到独立监听上。未设置时 `/api/auth`、`/api/admin` 与面板的路由**一条都不注册**，主端口上访问即 404——不存在「都挂在同一个端口」的回退 |
| `ADMIN_HOST` | 否 | `127.0.0.1` | 管理面的监听地址，仅 `ADMIN_PORT` 非空时生效 |
| `DATA_DIR` | 否 | `/data` | 唯一状态目录，`-data` 参数优先级更高 |
| `TRUSTED_PROXIES` | 否 | 空（不信任） | 逗号分隔的 IP 或 CIDR |
| `RELEASE_FETCH_ALLOW` | 否 | 空（只允许公网） | 逗号分隔的 IP 或 CIDR；发布下载允许连接这些内网地址 |
| `ET_CLI` | 否 | 空 | `easytier-cli` 路径；为空表示这台控制面不签发也不撤销凭据，两条凭据路由与「删除还有凭据记录的设备」都返回 409 `credential_channel_unconfigured`。非空时必须给出 `ET_RPC_ADDR` 或 `ET_RPC_SOCKET` |
| `ET_RPC_ADDR` | 与 `ET_RPC_SOCKET` 二选一 | — | 种子 management RPC 的 `ip:port`；与 `ET_RPC_SOCKET` 同时给出时拒绝启动 |
| `ET_RPC_SOCKET` | 与 `ET_RPC_ADDR` 二选一 | — | 宿主挂进来的 unix socket 路径。控制面启动时把它桥成 `127.0.0.1` 的临时端口，因为 `easytier-cli -p` 只接受 `ip:port`；路径不存在或不是 socket 时拒绝启动 |
| `MAX_AUTH_CONCURRENCY` | 否 | 32 | `/api/auth` 并发上限 |
| `MAX_API_CONCURRENCY` | 否 | 128 | 管理面（`/api/admin/*`）并发上限 |
| `MAX_HEARTBEAT_CONCURRENCY` | 否 | 255 | 心跳并发上限。比别的闸宽：全网每台设备每 30 秒一次，不能与管理面抢槽 |
| `MAX_STATIC_CONCURRENCY` | 否 | 64 | 静态资源并发上限 |
| `AUTH_TOKEN` | 是 | — | 管理台唯一凭证，`^[A-Za-z0-9_]{16,128}$`；启动时哈希，明文读完即从环境表移除 |
| `SESSION_SIGNING_KEY` | 否 | 随机 | Bearer 的 HMAC 密钥，`^[A-Za-z0-9_]{32,128}$`；轮换它等于吊销全部已发凭证 |
| `READYZ_TOKEN` | 否 | 空 | 非空时 `/readyz` 必须带同值 token；读入后立即从环境表移除 |
| `GOMEMLIMIT` | 否 | 128MiB | 未设置时由程序设置该软上限 |

数值型变量解析失败或越界时直接拒绝启动，退出码 1。

## 10. 日志与生命周期

- 日志是 JSON 行，只写 stdout；每条访问日志带 `client_ip`、`method`、`path`、`status`、`duration_ms`、`timestamp`；`/livez` 不记；
- 启动成功后打印 `server started`，停止时依次打印 `shutdown signal received`、`server shutdown`；
- 收到 SIGINT/SIGTERM 后用 5 秒上限优雅关闭：超时退出码 254，关闭数据库失败退出码 255，正常 0。
