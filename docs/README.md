# 文档

本目录维护设备面与管理面的 HTTP 契约、磁盘格式，以及跨端实现约定。涉及协议或磁盘格式的变更先更新对应契约，再修改实现。设计取舍集中在各仓库的 `DESIGN.md`。

## 契约

| 文档 | 范围 |
| --- | --- |
| [设备面 HTTP](contract/device-api.md) | 心跳请求、认证、响应结构与凭据交付 |
| [管理面 HTTP](contract/admin-api.md) | 管理会话、设备、分组、配置模板、服务清单、发布入口与日志查询 |
| [服务端](contract/server.md) | 监听与存储、运行探针、数据模型、摘要哈希、服务清单、凭据事务 |
| [客户端](contract/client.md) | 本地状态、心跳调度、配置应用、core 生命周期与面板 |
| [发布与自动更新](contract/updates.md) | 工件与签名格式、发布校验、更新策略、安装事务与恢复 |

## 共享约定

- 线上的 JSON 字段使用 `camelCase`，如 `configHash`。客户端本地状态字段和 SQLite 列名使用 `snake_case`，如 `config_hash`。各层独立定义字段。
- API 错误对象含机器可读的 `code`，可附供人工排查的 `detail`。探针的响应见[运行探针](contract/server.md#运行探针)。
- 无响应体的写操作返回 `204`。心跳成功始终返回 `200` 与 JSON 对象。
- 已注册路由遇到不支持的方法时返回 `405`，`Allow` 列出支持的方法。支持 `GET` 的路由同时列出 `HEAD`。请求体上限由各接口定义。

## 安全与文案

| 文档 | 范围 |
| --- | --- |
| [安全机制](security.md) | 信任根、权限边界、密钥保护与残余风险 |
| [文案与 text id](i18n.md) | 清单格式、Rust 与 Go 调用约定、变更检查 |

## 仓库文档

| 仓库 | 设计与实现 |
| --- | --- |
| 根仓库 | [跨端设计](../DESIGN.md) |
| 客户端 | [设计](../client/DESIGN.md)、[模块](../client/MODULES.md)、[状态模型](../client/docs/states.md)、[流程](../client/docs/flows.md)、[EasyTier mini](../client/docs/easytier-mini.md) |
| 服务端 | [设计](../server/DESIGN.md)、[状态模型](../server/docs/states.md)、[管理面截图](../server/docs/) |

## 验收

| 范围 | 操作 |
| --- | --- |
| 服务端 | 在 `server/` 运行 `gofmt -l .`、`go vet ./...`、`go test ./... -count=1` 与 `go run github.com/golangci/golangci-lint/v2/cmd/golangci-lint@v2.15.0 run ./...`，检查 Go 格式、静态分析、测试；在 `server/frontend/` 运行 `pnpm install --frozen-lockfile && pnpm run format:check && pnpm run lint && pnpm typecheck`，检查前端 |
| 客户端 | 在 `client/` 运行 `cargo test`、`cargo clippy --all-targets -- -D warnings` 和 `cargo fmt --all --check` |
| 端到端 | 在 `server/` 运行 `DATA_DIR=./.data PORT=8080 go run .`（须设置 `AUTH_TOKEN` 和 `ADMIN_PORT`，`DATA_DIR` 用 `.data`，设备面默认端口为 `8080`），在管理面登记客户端公钥，再由客户端连接设备面 |
