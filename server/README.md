# mesh-server

EasyTier 控制面：设备台账、配置下发、客户端发布与心跳判定。单文件静态二进制，状态全部落在 `DATA_DIR`。

- 接口契约：[docs/](../docs/)
- 实现与部署：[DESIGN.md](DESIGN.md)

## 开发

```bash
just check        # gofmt + go vet + go test + 前端类型检查
just build        # 交叉编译 linux/amd64 与 linux/arm64 到 .dist/
just run          # 本地起一份，DATA_DIR=.data，PORT=8080
```

前端在 `frontend/`：`pnpm dev` 起 Vite（`/api` 代理到管理面 `127.0.0.1:8081`），`pnpm build` 产出 `frontend/dist`，
再由根目录 `web.go` 的 `//go:embed all:frontend/dist` 打进二进制。管理面默认不监听，调前端时要显式给出两个端口：
`PORT=8080 ADMIN_PORT=8081 just run`。

Windows 上跑 `just` 需要一个 bash（Git Bash 即可），`stop` 等 recipe 依赖 Linux 的 `ss`/`/proc`。

## 部署参考

线上在 seed-ali 的 k3s 上：清单在主机 `/home/admin/kubes/k8s.mesh-server.yaml`（`Deployment` +
`Service`，镜像从 ACR 拉），改完 `sudo kubectl apply -f`。清单只维护在主机上，不进仓库。

签发通道要两头对齐——清单里 `ET_RPC_SOCKET=/run/mesh/rpc.sock` 加一个 `/run/mesh` 的 hostPath
挂载，宿主上由 `mesh-rpc.socket` 创建这个文件、`systemd-socket-proxyd` 把连接转给
`127.0.0.1:15888`。

| 文件 | 作用 |
| --- | --- |
| `mesh-rpc.socket` | 监听 `/run/mesh/rpc.sock`，`SocketMode=0600` |
| `mesh-rpc.service` | 把该 socket 上的连接转给 EasyTier 的 loopback RPC |

`SocketMode=0600`、`SocketUser=admin`：容器以 root 运行，读 0600 的文件不受 uid 限制；
换成别的账号只影响宿主上谁能直接读这个 socket。这份单元不含任何秘密，`15888` 是 EasyTier
的默认 RPC 端口。

## 发布签名

发布包由发布私钥签名（CI 从 `MESH_RELEASE_KEY` 读取），控制面只验签、不签名。工具与验证共用 `signing` 包，格式不会两边各写一份。

```bash
go run ./tools/signpkg -newkey <私钥文件>        # 建一对密钥，打印公钥
go run ./tools/signpkg -key <私钥文件> -slot client \
    -platform windows/amd64 -version 2026.11.27-103 -sha256 <64 位摘要>
```

`-newkey` 打印的公钥要同时写进 `signing.PublicKeyHex` 与客户端 `crates/install/src/signing.rs`；两处不一致时客户端与启动器会拒装而非报错。私钥不进仓库、不随镜像分发。发布脚本会自动签包并提交 `appSignature`；清单签名由出包脚本在打包前完成，不经过控制面。

## 控制台

![设备列表](docs/admin-devices.png)

![设备详情](docs/admin-detail.png)
