package api

import (
	"context"
	"net/http"
	"strconv"
	"strings"

	"mesh-server/text"
)

// languageContextKey 是请求上下文里协商结果的键。类型只在本文件使用，别的包既
// 拿不到也写不进这个值。
type languageContextKey struct{}

// withLanguage 按 Accept-Language 协商响应语言，结果同时写进两个响应头与请求
// 上下文。它每次请求只跑一次：2xx、4xx、5xx 因此带的是同一组 Content-Language
// 与 Vary，处理函数按 requestLanguage 取文案。
func withLanguage(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		language := negotiateLanguage(r.Header.Get("Accept-Language"))
		header := w.Header()
		header.Set("Content-Language", string(language))
		header.Add("Vary", "Accept-Language")
		ctx := context.WithValue(r.Context(), languageContextKey{}, language)
		next.ServeHTTP(w, r.WithContext(ctx))
	})
}

// requestLanguage 是中间件给这次请求协商出的语言。没有中间件的调用（例如包的
// 单元测试）按缺省中文回答，与不带 Accept-Language 的请求一致。
func requestLanguage(r *http.Request) text.Language {
	if language, ok := r.Context().Value(languageContextKey{}).(text.Language); ok {
		return language
	}
	return text.DefaultLanguage
}

// negotiateLanguage 从 Accept-Language 里挑一门受支持的语言（RFC 9110 12.5.4
// 的简化版）：q 最大的胜出，同 q 保持请求里的先后，q=0 表示不接受。标签按主语言
// 子标签匹配，zh-CN 与 zh 都取中文，en-US 与 en 都取英文；`*` 取默认语言。没有
// 可用项——空头、只有不支持的语言——回落到默认中文。
func negotiateLanguage(header string) text.Language {
	best := text.Language("")
	bestQ := -1.0
	for _, item := range strings.Split(header, ",") {
		tag, quality, ok := languagePreference(item)
		if !ok || quality <= 0 {
			continue
		}
		language, ok := catalogLanguage(tag)
		if !ok {
			continue
		}
		if quality > bestQ {
			best, bestQ = language, quality
		}
	}
	if bestQ < 0 {
		return text.DefaultLanguage
	}
	return best
}

// languagePreference 解析一格 `tag;q=0.8`：返回小写标签与 q 值。q 缺省是 1，
// 超出 [0,1] 或解析不了时这一格不合法，整格跳过。
func languagePreference(item string) (tag string, quality float64, ok bool) {
	tag, params, _ := strings.Cut(item, ";")
	tag = strings.ToLower(strings.TrimSpace(tag))
	if tag == "" {
		return "", 0, false
	}
	quality = 1
	for _, param := range strings.Split(params, ";") {
		param = strings.TrimSpace(param)
		if param == "" {
			continue
		}
		name, value, found := strings.Cut(param, "=")
		if !found || !strings.EqualFold(strings.TrimSpace(name), "q") {
			continue // 其余参数与选语言无关
		}
		parsed, err := strconv.ParseFloat(strings.TrimSpace(value), 64)
		if err != nil || parsed < 0 || parsed > 1 {
			return "", 0, false
		}
		quality = parsed
	}
	return tag, quality, true
}

// catalogLanguage 把语言标签映射到清单语言。清单的语言码是 zh-cn 与 en-us，请求
// 标签只看主语言子标签：zh-CN 与 zh-Hans 都取中文，en-US 与 en-GB 都取英文；
// `*` 是任意语言，取默认中文。
func catalogLanguage(tag string) (text.Language, bool) {
	if tag == "*" {
		return text.DefaultLanguage, true
	}
	primary, _, _ := strings.Cut(tag, "-")
	switch primary {
	case "zh":
		return text.Chinese, true
	case "en":
		return text.English, true
	}
	return "", false
}
