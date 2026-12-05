// 归档的复核探针不属于控制面模块：它们引用当时的内部分包，随实现演进而不再编译。
// 放进独立的 module，`go build ./...` 与 `go test ./...` 就不会把历史产物算进构建。
module mesh-server/code-reviews

go 1.27.3
