# mesh-server

EasyTier 控制面：设备台账、配置下发、客户端发布与心跳判定。单文件静态二进制，状态全部落在 `DATA_DIR`。

- 接口契约：[docs/](../docs/)
- 实现与部署：[DESIGN.md](DESIGN.md)

## 开发

```bash
# 检查：gofmt 门禁、go vet、golangci-lint、测试与前端 lint/格式/类型
test -z "$(gofmt -l .)" && go vet ./... && go test ./... -count=1
go run github.com/golangci/golangci-lint/v2/cmd/golangci-lint@v2.15.0 run ./...
(cd frontend && pnpm install --frozen-lockfile && pnpm run format:check && pnpm run lint && pnpm typecheck)

# 构建：前端产物嵌入二进制，再交叉编译 linux/amd64 与 linux/arm64 到 dist/
(cd frontend && pnpm install --frozen-lockfile && pnpm build)
for arch in amd64 arm64; do CGO_ENABLED=0 GOOS=linux GOARCH=$arch \
    go build -ldflags="-w -s -X main.version=2026.12.11-1" -trimpath -o dist/mesh-server-linux-$arch .; done

# 本地运行：DATA_DIR=.data，PORT=8080
DATA_DIR=./.data PORT=8080 go run .
```

`-X main.version=<版本>` 注入的版本写进启动日志；本地不注入时为 `dev`，镜像由 `VERSION` 构建参数注入。

前端在 `frontend/`：`pnpm dev` 起 Vite（`/api` 代理到管理面 `127.0.0.1:8081`），`pnpm build` 产出 `frontend/dist`，
再由根目录 `web.go` 的 `//go:embed all:frontend/dist` 打进二进制。管理面默认不监听，调前端时要显式给出两个端口：
`DATA_DIR=./.data PORT=8080 ADMIN_PORT=8081 go run .`。

## 部署参考

线上在 seed-ali 的 k3s 上：清单在主机 `/home/admin/kubes/k8s.mesh-server.yaml`（`Deployment` +
`Service`，镜像从 ACR 拉），改完 `sudo kubectl apply -f`。清单只维护在主机上，不进仓库。

签发通道要清单与宿主两头对齐：清单给出 `ET_RPC_SOCKET=/run/mesh/rpc.sock` 与 `/run/mesh`
的只读 hostPath，宿主上由 `mesh-rpc.socket` 与 `systemd-socket-proxyd` 把连接转给种子回环
RPC。挂载、权限与桥接细节见 [DESIGN.md](DESIGN.md)「种子 RPC 与凭据签发」。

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
