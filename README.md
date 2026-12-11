# mesh

自建 mesh VPN：一个控制面、一个可自更新的客户端，组网用打过补丁的 EasyTier；直连优先，打不通走中继。

## 组成

| 路径 | 技术 | 职责 |
| --- | --- | --- |
| `client/` | Rust workspace，10 个 crate | 客户端与启动器：托盘与面板、配置应用、心跳、凭据、更新与安装事务 |
| `client/easytier/` | 上游钉版与补丁 | 组网内核 `easytier-mini` 的构建输入（`upstream.txt`、`mini.patch`） |
| `server/` | Go 与 Vue | 控制面：设备面心跳与凭据签发、管理面 API 与面板、发布记录；`tools/signpkg` 负责签名 |
| `docs/` | Markdown | HTTP 与磁盘契约、安全说明 |
| `.github/workflows/` | GitHub Actions | 内核与客户端构建、控制面镜像、发版 |

控制面是一个二进制加一个 SQLite 数据库（`DATA_DIR`），不转发流量。

## 架构

```mermaid
flowchart LR
    client["设备：mesh-client 与 easytier-mini"] <--> peer["种子节点与其它节点"]
    client -- "心跳：配置 / 凭据 / 更新载荷" --> server["控制面 mesh-server"]
    server -- "签名响应" --> client
    admin["管理面板"] --> server
    release["GitHub Release：客户端包<br/>MESH3 包签名与 MESH4 清单签名"] --> client
```

身份、入网与发布彼此独立：

| 环节 | 机制 | 失效后果 |
| --- | --- | --- |
| 身份 | 设备身份是一把 Ed25519 公钥，人手抄的是公开值；正式节点另用 `secure.key` 与 `network_secret` | 私钥泄露等于该节点身份被冒用 |
| 入网 | 普通节点用控制面签发的凭据，可撤销；凭据私钥封给设备公钥后随心跳下发，控制面不落库 | 撤销后数秒内被全网剔除 |
| 发布 | 包（`MESH3`）与清单（`MESH4`）各一份签名，公钥编进客户端、启动器与控制面 | 控制面被拿下只能拒绝服务，不能下发任意包 |

数据面由各节点直连或经种子中继，控制面只下发配置、凭据与更新载荷。理由见
[DESIGN.md](DESIGN.md) 与 [docs/security.md](docs/security.md)。

## 依赖

| 工具 | 版本来源 | 用途 |
| --- | --- | --- |
| Rust | `client/rust-toolchain.toml`（1.100.1） | 客户端、启动器 |
| Go | `server/go.mod`（1.27.5） | 控制面、`signpkg` |
| Node、pnpm | 版本钉在 `.github/workflows/` | 两端前端 |
| musl-gcc | 发行版包 | Linux 静态客户端与内核 |
| NSIS 3 | 自行安装 | Windows 安装包 |
| protoc、VC-LTL、YY-Thunks | 自行安装 | Windows 下构建 mini 内核 |

## 构建

客户端：面板产物由 `include_dir!` 嵌入二进制，需先构建前端。

```bash
cd client/frontend && pnpm install --frozen-lockfile && pnpm build
cd .. && cargo build --release -p mesh-client -p mesh-launcher
```

控制面：

```bash
cd server/frontend && pnpm install --frozen-lockfile && pnpm build
cd .. && for arch in amd64 arm64; do CGO_ENABLED=0 GOOS=linux GOARCH=$arch \
    go build -ldflags="-w -s -X main.version=2026.12.11-1" -trimpath \
    -o dist/mesh-server-linux-$arch .; done   # 产物在 server/dist/
DATA_DIR=./.data PORT=8080 go run .   # 本机运行，状态落在 server/.data
```

mini 内核的构建需要 protoc 与 VC-LTL/YY-Thunks，步骤见
[client/docs/easytier-mini.md](client/docs/easytier-mini.md)；CI 由
`.github/workflows/build-minimal-easytier-{windows,linux}.yml` 各构建一份。出包脚本在 `build/`，不入库。

## 验证

```bash
cd client
cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all
cd server && test -z "$(gofmt -l .)" && go vet ./... && go test ./... -count=1 && \
    go run github.com/golangci/golangci-lint/v2/cmd/golangci-lint@v2.15.0 run ./...
cd server/frontend && pnpm install --frozen-lockfile && pnpm run format:check && pnpm run lint && pnpm typecheck
```

push 触发 `ci`（上述客户端检查）与 `build-server-image`（多架构镜像，推 GHCR 与阿里云 ACR）。

## 发布

推送 `v<版本>` tag（版本号 `YYYY.MM.DD-N`）触发 `release.yml`，步骤如下：

1. 构建两个平台的 `easytier-mini`；
2. 构建两个平台的客户端包：`mesh-client-<版本>-<平台>.tar.zst`、`mesh-portable-<版本>-<平台>.*`，
   Windows 另有 `mesh-setup-<版本>-windows-amd64.exe`；
3. 上传到 GitHub Release，附 `publish-<平台>.txt`（url、sha256、签名，供控制面登记）。

包签名、自动更新与安装事务的规则见 [docs/contract/updates.md](docs/contract/updates.md)。

## 安装布局

| | 安装根（程序，可只读） | 数据根（可变状态） |
| --- | --- | --- |
| Windows | `%ProgramFiles%\hiromuraki\mesh\` | `%LOCALAPPDATA%\hiromuraki\mesh\` |
| Linux | 部署决定 | `/var/lib/hiromuraki/mesh/` |

安装根放启动器与两个槽（`bin/alice`、`bin/bob`，`bin/current` 指出当前槽）；数据根放身份、配置、
日志与待装包。升级由客户端写候选槽、启动器换槽，安装包不参与。

## 文档

| 入口 | 内容 |
| --- | --- |
| [docs/README.md](docs/README.md) | 文档索引 |
| [docs/contract/](docs/contract/) | 设备面与管理面 HTTP、磁盘格式、更新与安装 |
| [docs/security.md](docs/security.md) | 信任根、权限边界、残余风险 |
| [DESIGN.md](DESIGN.md) | 跨端设计取舍 |
| [client/DESIGN.md](client/DESIGN.md)、[server/DESIGN.md](server/DESIGN.md) | 单侧设计 |

## 许可

GPL-3.0，全文见 [LICENSE](LICENSE)。
