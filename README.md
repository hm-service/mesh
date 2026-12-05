# mesh

自建 mesh VPN：一个控制面、一个能自更新的客户端，种子是四台自有公网机器。直连优先，打不通走中继。

约定与取舍分散在三处：线上 HTTP 与磁盘格式在 [docs/contract/](docs/contract/)，为什么这么设计在
[DESIGN.md](DESIGN.md) 与 [client/DESIGN.md](client/DESIGN.md)，工作约定、本机环境与线上设备在
[AGENTS.md](AGENTS.md)。这份文件只讲「目录里都是什么」与「怎么构建」。

## 目录

| 路径 | 内容 |
| --- | --- |
| `client/` | Rust 客户端：十个 crate + `frontend/`（面板）+ `easytier/`（内核补丁与上游钉版）。启动器也在这里（`crates/launcher`） |
| `server/` | Go 控制面 + Vue 管理面板，发布签名工具 `tools/signpkg` 也在里面 |
| `build/` | 出包脚本（**不入库**）：编客户端、编内核、打标、发布、NSIS 安装包 |
| `dist/` | 产物目录（**不入库**）：`bin/`、`runtime/`、`release/`、`mesh.exe` |
| `docs/` | 契约、安全机制、部署说明 |
| `client-prototype/` | 旧的 Go 客户端，只作参考，不再构建 |

`build/` 与 `dist/` 都不进仓库：怎么出包按这台机器的工具链写，产物随时可以重来。

## 依赖

| 工具 | 版本 | 用途 |
| --- | --- | --- |
| Rust | `client/rust-toolchain.toml` 钉（1.100.0） | 客户端与启动器 |
| Go | `server/go.mod` 钉（1.27.3） | 控制面与 `signpkg` |
| pnpm | 系统安装 | 前端构建（`client/frontend/`、`server/frontend/`） |
| WSL2 + `musl-gcc` | — | Linux 客户端交叉编译（musl 静态） |
| NSIS | 3.13 | Windows 安装包 |
| zstd | `build/tools/` 自带 | 确定性打发布包 |

`pnpm` 只用 `C:\Users\me\AppData\Roaming\npm\pnpm.cmd`，PATH 里靠前那份是 harness 自带的，版本不同。

## 构建

Windows 客户端与安装包：

```pwsh
.\build\app.ps1 -Version 2026.11.29-10        # 编客户端 + 搭运行时 + 签名清单 → dist/bin
.\build\launcher.ps1 -Version 2026.11.29-10   # 启动器 → dist/mesh.exe
.\build\release.ps1                          # 确定性 tar.zst → dist/release
.\build\installer.ps1                        # → dist/release/mesh-setup-<版本>.exe
```

Linux 客户端在 WSL 里编（源码先 rsync 到 ext4，在 `/mnt` 下编会慢十几倍），再回 Windows 签清单：

```bash
rsync -a --exclude target --exclude .git /mnt/s/local/repos/mesh/client/ ~/repos/mesh-client-build/
cd ~/repos/mesh-client-build
export MESH_VERSION=<版本>
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=musl-gcc \
  cargo build --release --target x86_64-unknown-linux-musl -p mesh-client -p mesh-launcher
```

```pwsh
.\build\app-linux.ps1 -Version <版本> -BinDir dist\linux-<版本>\bin   # 只写清单并签名
```

**顺序不能反**：`bin/<槽>/version.json` 是控制面判断「要不要更新」的唯一依据，先有它再打包。
内核来自 `dist/runtime/<平台>/`，由 `build/easytier.ps1` 从钉住的上游提交编出（换内核才需要跑）。

## 发布

```pwsh
.\build\publish.ps1 -Version <版本> -Platform windows/amd64 -Package <包> -Notes '改了什么' -AutoUpdate
.\build\publish.ps1 -Version <版本> -Platform windows/amd64 -Launcher dist\mesh.exe
```

客户端包在前、启动器在后。`seed-ali` 的 `autoUpdate` 是 `false`：它要当 manager，得保留自己的
完整内核，所以单独出包、手动 `mesh --file` 装。发版细节见 [AGENTS.md](AGENTS.md)「构建与发布」。

## 装在哪

| | 程序 | 数据 |
| --- | --- | --- |
| Windows | `%ProgramFiles%\hiromuraki\mesh\`（安装包） | `%LOCALAPPDATA%\hiromuraki\mesh\` |
| Linux | 部署决定（当前 `/opt/mesh`） | `/var/lib/hiromuraki/mesh/` |

安装根只放程序（两个槽 + 启动器），数据根放身份、配置、日志与待装包。升级由客户端写候选槽、
启动器换槽，安装包不参与。

## 文档

- [docs/README.md](docs/README.md)：文档入口
- [docs/contract/](docs/contract/)：设备 API、管理 API、更新与磁盘格式
- [docs/security.md](docs/security.md)：信任根、每层的失败后果、残余风险

## 许可

GPL-3.0，全文见 [LICENSE](LICENSE)。
