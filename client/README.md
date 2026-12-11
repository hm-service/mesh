# client

Mesh 客户端的 Rust 实现。两个平台同一套安装布局：

- **Windows**：桌面形态，托盘常驻，控制面板在默认浏览器里打开（回环端口）。
- **Linux**：headless，由 systemd 拉起 `mesh`（常驻启动器），面板同样只监听回环。

安装根里的启动器 `mesh` / `mesh.exe` 也在这个仓库（`crates/launcher`）。

## 目录

| crate | 位置 | 职责 |
| --- | --- | --- |
| `mesh-text` | `crates/text` | 语言清单与 `get` / `format`，不依赖任何 workspace 内部 crate |
| `mesh-install` | `crates/install` | 安装根形状、`bin/<槽>/version.json`、版本序、失败计数、清单签名、两个锁 |
| `mesh-state` | `crates/state` | `config/` 下的身份与配置（`client.json`、密钥、`config.toml`） |
| `mesh-remote` | `crates/remote` | 设备面 HTTP：心跳与签名、整包下载、凭据解封 |
| `mesh-etrpc` | `crates/etrpc` | core 的 rpc portal：帧、手写 protobuf、三个查询 |
| `mesh-core` | `crates/core` | `easytier-core` 子进程托管（Job、输出泵、停止、就绪探测） |
| `mesh-engine` | `crates/engine` | 状态机：连接循环、心跳、配置同步、core 启停、401、更新、快照 |
| `mesh-panel` | `crates/panel` | 本地面板：回环监听、`/api` 路由、嵌入前端 |
| `mesh-client` | `crates/client` | bin `mesh-client`：CLI、单实例、线程装配、headless、托盘 |
| `mesh-launcher` | `crates/launcher` | bin `mesh`：拉起、等启动确认、装包与回滚 |

`frontend/` 是面板的前端（pnpm + Vue 3 + Vite），编译期被 `mesh-panel` 嵌进二进制。
依赖方向由 `crates/client/tests/dependency_direction.rs` 盯着，模块划分与硬规则见 [MODULES.md](MODULES.md)。

## 构建

```pwsh
cd frontend; pnpm build      # 面板必须先有 dist，否则 cargo build 直接失败
cargo build --release        # 全部二进制：target/release/mesh-client.exe 与 mesh.exe
```

出包、交叉编译与发布用仓库根下不入库的 `build/` 脚本，见根 `AGENTS.md`「构建与发布」。

构建是可复现的：`.cargo/config.toml` 给 Windows 目标加了 `/Brepro`，链接器不再把当前时间与随机 PDB GUID 写进产物。同一个 commit、同一份 `Cargo.lock` 两次构建的 `sha256` 相同，控制面按版本记着的摘要因此不会因为重跑发布而对不上。

## 测试

```pwsh
cargo test                   # 单元测试与集成测试
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
```

托盘、UAC、开机自启与更新交接只能真机验证：Windows 客户端建 TUN 需要管理员权限，启动必然走 UAC。

## 运行

```pwsh
.\target\debug\mesh-client.exe --help   # 参数表
.\target\debug\mesh-client.exe --root <目录>   # 装到别处试
```

生产形态永远经启动器：`dist/mesh.exe` 或 `dist/mesh`。安装布局、配置热更新、core 管理、
更新与自启的行为见 [../docs/contract/client.md](../docs/contract/client.md) 与 [../docs/contract/updates.md](../docs/contract/updates.md)；
这一侧的取舍见 [DESIGN.md](DESIGN.md)。
