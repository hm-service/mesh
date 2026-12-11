// Package i18n 嵌入后端的语言清单：server/i18n/*.lang 是 UTF-8 编码的 JSON 对象。
//
// 单独成包是因为 go:embed 只能引用本包目录内的文件，text 包按语言码从这里读取。
package i18n

import "embed"

// Files 是编译期嵌入的清单集合，文件名即语言码（zh-cn.lang、en-us.lang）。
//
//go:embed *.lang
var Files embed.FS
