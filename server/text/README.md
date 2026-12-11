# text

控制面的文案清单：`server/i18n/zh-cn.lang` 与 `server/i18n/en-us.lang`，代码里只引用 `ids.go` 的常量，不写裸字符串。

业务层只返回「id + 参数」，不决定语言；HTTP 层按请求协商出的语言渲染：

```go
return text.New(text.AppPlatformInvalid)
return text.Wrap(text.AppDecompressFailed, err)
httpx.WriteErrorDetail(w, http.StatusBadRequest, "invalid_argument", message.ErrorIn(requestLanguage(r)))
```

## 文件

| 文件 | 用途 |
| --- | --- |
| `server/i18n/zh-cn.lang` | 中文清单，缺省语言 |
| `server/i18n/en-us.lang` | 英文清单，与中文同键集、同占位符 |
| `ids.go` | 清单里每个 id 的常量 |
| `text.go` | `Get`／`Format`（中文）、`GetIn`／`FormatIn`（按语言）与 `New`／`Wrap`（业务层错误）；包初始化时解析两份，解析失败直接 panic |

## 清单格式

- 一个 JSON 对象：键是 id，值是非空的字符串；UTF-8 无 BOM，LF 换行，文件以换行结束。JSON 没有注释。
- key 是 `<包>.<类>.<标识>`：字符集 `[a-z0-9_.]`，三段点分。类取 `text`（响应里的 detail）或 `error`（Go error 的文案），`log` 留给日志但控制面不再使用。
- value 里只有 `{0}`、`{1}`… 这些占位符，从 0 开始连续编号，不允许别的花括号；`Format` 用 `fmt.Sprint` 替换，要引号就在文案里写 `「{0}」`。
- 两份清单的键集、条目数与每条的占位符必须相同；value 不为空，同一个键不出现两次（`parse` 与测试都会拦下来）。
- 中文标点用全角（`：`、`，`、`（）`、`「」`），`--flag`、路径、占位符与英文单词原样保留。

## 运行时

- 包初始化时解析两份清单。`Get`／`Format` 固定中文，`GetIn`／`FormatIn` 按 `text.Language`（`text.Chinese` 即 `zh-cn`、`text.English` 即 `en-us`）取值，未知语言回落到中文。
- 业务层不决定语言：错误只带 id 与实参（`text.New`），或再包住一条底层错误（`text.Wrap`）。`Error()` 用缺省中文渲染（既有断言与直接打印读它），`ErrorIn(lang)` 按语言渲染，嵌套的文案实参与被包住的 cause 跟着同一语言走。
- `LogValue` 让 `slog` 固定用英文渲染 `*text.Error`：服务日志是英文，只有响应文案跟着请求语言。
- 清单由 `server/i18n` 包嵌入（`go:embed` 只能引用包目录内的文件），本包负责解析与查表。
- 本包不做语言协商：协商在 HTTP 层（`server/api/lang.go` 读 `Accept-Language`，按主语言子标签 `zh`／`en` 匹配），这里不读请求、不读环境变量、不看系统区域设置。
- `Get(id)` 查不到就原样返回 id；`Format(id, args...)` 实参不足时那个占位符原样留下（`debug` 构建里往 stderr 报一行），不 panic。
- 内嵌清单解析失败是构建缺陷，包初始化时当场 panic（进程起不来，而不是每条文案退化成 id）。

## 加一条

1. 在 `ids.go` 加常量，值就是 id。
2. `server/i18n/zh-cn.lang` 与 `server/i18n/en-us.lang` 各加同一个键，占位符编号一致。
3. 业务层错误写 `text.New(id, args...)` 或 `text.Wrap(id, err, args...)`；HTTP 层的 `detail` 写 `text.GetIn(requestLanguage(r), ...)`／`text.FormatIn(...)`，或经 api 的统一出口用 `ErrorIn(requestLanguage(r))` 渲染 `*text.Error`。日志文案不进清单，固定英文。
4. `cd server && go test ./text/`：键集、占位符、常量与条目的一一对应都在这里卡着。
