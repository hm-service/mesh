// Package text 集中控制面的文案：语言清单在 server/i18n/ 下（JSON），代码只引用
// ids.go 里的 id。
//
// 运行时装两份清单，按调用方给的语言查表。语言由 HTTP 层从 Accept-Language 协商
// （api/lang.go），这里不做协商，也不看环境变量或系统区域设置。
package text

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"strconv"
	"strings"

	"mesh-server/i18n"
)

// Language 是一份清单的语言。值同时用作响应的 Content-Language 标签。
type Language string

const (
	// Chinese 是默认语言：没有协商结果或协商不到受支持的语言时用它。
	Chinese Language = "zh-cn"
	// English 是与中文同键集的另一份完整清单。
	English Language = "en-us"
	// DefaultLanguage 是缺省语言，Get 与 Format 用它。
	DefaultLanguage = Chinese
)

const (
	// chineseFile 是中文清单，也是 Get 与 Format 读取的那一份。
	chineseFile = "zh-cn.lang"
	// englishFile 是英文清单：与中文同键集、同占位符。
	englishFile = "en-us.lang"
)

// catalogs 是包初始化时解析好的两份表，键是语言。清单在编译期嵌入，解析失败说明
// 这次构建的文案是坏的，直接让进程起不来，而不是让每条文案静默退化成 id。
var catalogs = map[Language]map[string]string{
	Chinese: mustLoad(chineseFile),
	English: mustLoad(englishFile),
}

// Get 返回 id 对应的中文文案；清单里没有这个 id 时原样返回 id，不 panic。
func Get(id string) string {
	return GetIn(DefaultLanguage, id)
}

// GetIn 返回 id 在 lang 清单里的文案。清单里没有这个 id 时原样返回 id；lang 不是
// 受支持的语言时按默认中文取，调用点因此不必先校验协商结果。
func GetIn(lang Language, id string) string {
	message, ok := catalogOf(lang)[id]
	if !ok {
		return id
	}
	return message
}

// Format 把中文文案里的 {0}、{1}… 换成 args 里对应位置的实参（fmt.Sprint 的字符串）。
// 实参不够时那个占位符原样留下，其余照常替换：调用点写错了不至于 panic，debug
// 构建里由 reportMissing 另行报出来。替换只走一遍，实参里的花括号不会再被解释。
func Format(id string, args ...any) string {
	return format(DefaultLanguage, id, Get(id), args...)
}

// FormatIn 与 Format 相同，只是模板按 lang 取。
func FormatIn(lang Language, id string, args ...any) string {
	return format(lang, id, GetIn(lang, id), args...)
}

// format 是 Format 与 FormatIn 共用的替换：id 只用于诊断，lang 决定嵌套文案
// （实参里装着一条 *Error）按哪种语言渲染，message 是要展开的模板。
func format(lang Language, id, message string, args ...any) string {
	var b strings.Builder
	b.Grow(len(message))
	for i := 0; i < len(message); {
		if message[i] != '{' {
			b.WriteByte(message[i])
			i++
			continue
		}
		digits, width, ok := placeholderAt(message[i:])
		if !ok {
			b.WriteByte('{')
			i++
			continue
		}
		index, err := strconv.Atoi(digits)
		switch {
		case err != nil:
			b.WriteString(message[i : i+width])
		case index < len(args):
			if nested, ok := args[index].(*Error); ok {
				b.WriteString(nested.ErrorIn(lang))
			} else {
				fmt.Fprint(&b, args[index])
			}
		default:
			reportMissing(id, index)
			b.WriteString(message[i : i+width])
		}
		i += width
	}
	return b.String()
}

// Error 是业务层返回的错误：只带 id 与实参，渲染留给调用它的那一层。Error() 用
// 缺省中文渲染（现有断言与直接打印读它）；ErrorIn 按语言渲染，HTTP 层用它生成
// detail；LogValue 固定英文，服务日志不随请求语言变化。
type Error struct {
	// Key 是清单里的 id。
	Key string
	// Args 是模板的实参，按 {0}、{1}… 的位置取用。
	Args []any
	// err 是被这条文案包住的底层错误；nil 表示这条错误只有文案。
	err error
}

// New 返回一条只有文案的错误。
func New(id string, args ...any) *Error {
	return &Error{Key: id, Args: args}
}

// Wrap 在 cause 外面包一条文案：渲染时文案在前、cause 用冒号接在后面，Unwrap
// 保留 errors.Is/As 的包裹语义。
func Wrap(id string, cause error, args ...any) *Error {
	return &Error{Key: id, Args: args, err: cause}
}

// Error 用缺省中文渲染。
func (e *Error) Error() string { return e.ErrorIn(DefaultLanguage) }

// ErrorIn 按语言渲染这条错误：先取 lang 的模板，再按同一语言渲染嵌套的文案实参
// 与被包住的 cause；cause 是标准库或数据库错误时原样保留它的文本。
func (e *Error) ErrorIn(lang Language) string {
	message := FormatIn(lang, e.Key, e.Args...)
	if e.err == nil {
		return message
	}
	separator := "："
	if lang == English {
		separator = ": "
	}
	return message + separator + causeIn(lang, e.err)
}

// Unwrap 返回被包住的底层错误。
func (e *Error) Unwrap() error { return e.err }

// LogValue 让结构化日志固定用英文渲染这条错误：服务日志是英文，只有响应文案
// 跟着请求语言。
func (e *Error) LogValue() slog.Value { return slog.StringValue(e.ErrorIn(English)) }

// causeIn 按语言渲染 cause：包着的也是一条文案错误时继续按同一语言取，
// errors.Join 出来的多因错误逐条渲染，其余错误原样保留。
func causeIn(lang Language, cause error) string {
	if textErr, ok := cause.(*Error); ok {
		return textErr.ErrorIn(lang)
	}
	if joined, ok := cause.(interface{ Unwrap() []error }); ok {
		causes := joined.Unwrap()
		parts := make([]string, 0, len(causes))
		for _, child := range causes {
			if child != nil {
				parts = append(parts, causeIn(lang, child))
			}
		}
		return strings.Join(parts, "\n")
	}
	return cause.Error()
}

// catalogOf 取 lang 的清单；未知语言回落到默认中文，与 GetIn 的说明一致。
func catalogOf(lang Language) map[string]string {
	if table, ok := catalogs[lang]; ok {
		return table
	}
	return catalogs[DefaultLanguage]
}

// placeholderAt 匹配 s 开头的 {数字}，返回里面的数字与整个占位符的宽度。
func placeholderAt(s string) (digits string, width int, ok bool) {
	end := strings.IndexByte(s, '}')
	if end < 2 { // {} 或者根本没有右花括号
		return "", 0, false
	}
	digits = s[1:end]
	for i := 0; i < len(digits); i++ {
		if digits[i] < '0' || digits[i] > '9' {
			return "", 0, false
		}
	}
	return digits, end + 1, true
}

// mustLoad 解析一份清单。内嵌的清单坏了是构建缺陷（测试覆盖清单本身），包初始化
// 时当场 panic，而不是让每条文案都退化成 id。
func mustLoad(name string) map[string]string {
	raw, err := i18n.Files.ReadFile(name)
	if err != nil {
		panic("text: cannot read " + name + ": " + err.Error())
	}
	table, err := parse(name, string(raw))
	if err != nil {
		panic("text: " + err.Error())
	}
	return table
}

// parse 解析一份清单。清单是一个 JSON 对象：键是 id，值是非空字符串，同一个键
// 不能出现两次；键的形状由 validateKey 检查。
func parse(name, src string) (map[string]string, error) {
	decoder := json.NewDecoder(strings.NewReader(src))
	opening, err := decoder.Token()
	if err != nil {
		return nil, fmt.Errorf("%s: %w", name, err)
	}
	if delimiter, ok := opening.(json.Delim); !ok || delimiter != '{' {
		return nil, fmt.Errorf("%s: not a JSON object", name)
	}
	table := make(map[string]string)
	for decoder.More() {
		token, err := decoder.Token()
		if err != nil {
			return nil, fmt.Errorf("%s: %w", name, err)
		}
		key, ok := token.(string)
		if !ok {
			return nil, fmt.Errorf("%s: key %v is not a string", name, token)
		}
		var value string
		if err := decoder.Decode(&value); err != nil {
			return nil, fmt.Errorf("%s: %s: %w", name, key, err)
		}
		if err := validateKey(key); err != nil {
			return nil, fmt.Errorf("%s: %w", name, err)
		}
		if value == "" {
			return nil, fmt.Errorf("%s: %s has an empty value", name, key)
		}
		if _, duplicate := table[key]; duplicate {
			return nil, fmt.Errorf("%s: duplicate key %s", name, key)
		}
		table[key] = value
	}
	if _, err := decoder.Token(); err != nil {
		return nil, fmt.Errorf("%s: %w", name, err)
	}
	if _, err := decoder.Token(); err != io.EOF {
		return nil, fmt.Errorf("%s: unexpected data after the JSON object", name)
	}
	return table, nil
}

// validateKey 检查 key 的形状：字符集是 [a-z0-9_.]，三段点分且都非空，类取
// text、log 或 error。
func validateKey(key string) error {
	if key == "" {
		return errors.New("key is empty")
	}
	for _, r := range key {
		if (r < 'a' || r > 'z') && (r < '0' || r > '9') && r != '_' && r != '.' {
			return fmt.Errorf("key %q has a character outside [a-z0-9_.]", key)
		}
	}
	parts := strings.Split(key, ".")
	if len(parts) != 3 || parts[0] == "" || parts[1] == "" || parts[2] == "" {
		return fmt.Errorf("key %q is not <package>.<class>.<name>", key)
	}
	switch parts[1] {
	case "text", "log", "error":
	default:
		return fmt.Errorf("key %q has class %q, want text, log or error", key, parts[1])
	}
	return nil
}
