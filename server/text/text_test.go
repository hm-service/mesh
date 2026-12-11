package text

import (
	"bytes"
	"errors"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"reflect"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"testing"
	"unicode/utf8"

	"mesh-server/i18n"
)

// placeholderPattern 是测试自己的占位符识别：不复用 text.go 的 placeholderAt，
// 否则它坏了这一层也跟着坏。
var placeholderPattern = regexp.MustCompile(`\{(\d+)\}`)

// readLang 读出并解析一份清单。清单里出现重复 key 或空 value 时 parse 会报错，
// 所以读得过这两份文件本身就已经排除了这两种情况。
func readLang(t *testing.T, name string) map[string]string {
	t.Helper()
	raw, err := i18n.Files.ReadFile(name)
	if err != nil {
		t.Fatalf("read %s: %v", name, err)
	}
	table, err := parse(name, string(raw))
	if err != nil {
		t.Fatalf("parse %s: %v", name, err)
	}
	return table
}

func readBothLangs(t *testing.T) (chinese, english map[string]string) {
	t.Helper()
	return readLang(t, chineseFile), readLang(t, englishFile)
}

func TestLanguageFilesHaveTheSameKeys(t *testing.T) {
	chinese, english := readBothLangs(t)
	for id := range chinese {
		if _, ok := english[id]; !ok {
			t.Errorf("en-us.lang has no %s", id)
		}
	}
	for id := range english {
		if _, ok := chinese[id]; !ok {
			t.Errorf("zh-cn.lang has no %s", id)
		}
	}
	if len(chinese) != len(english) {
		t.Fatalf("zh-cn.lang has %d entries, en-us.lang has %d", len(chinese), len(english))
	}
}

// TestLanguageFilesHaveTheSamePlaceholders pins that a translation keeps the
// placeholders of the Chinese entry: an English value that drops {1} silently
// discards an argument. Word order may differ, so only the set is compared.
func TestLanguageFilesHaveTheSamePlaceholders(t *testing.T) {
	chinese, english := readBothLangs(t)
	for id, chineseValue := range chinese {
		englishValue, ok := english[id]
		if !ok {
			continue // TestLanguageFilesHaveTheSameKeys reports the missing key
		}
		chineseIndexes, err := placeholderIndexes(chineseValue)
		if err != nil {
			t.Errorf("zh-cn.lang: %s: %v", id, err)
			continue
		}
		englishIndexes, err := placeholderIndexes(englishValue)
		if err != nil {
			t.Errorf("en-us.lang: %s: %v", id, err)
			continue
		}
		if !reflect.DeepEqual(uniqueIndexes(chineseIndexes), uniqueIndexes(englishIndexes)) {
			t.Errorf("%s: placeholders are %v in zh-cn.lang and %v in en-us.lang", id, chineseIndexes, englishIndexes)
		}
	}
}

func TestLanguageFilesAreUtf8WithoutBom(t *testing.T) {
	for _, name := range []string{chineseFile, englishFile} {
		raw, err := i18n.Files.ReadFile(name)
		if err != nil {
			t.Fatalf("read %s: %v", name, err)
		}
		if !utf8.Valid(raw) {
			t.Fatalf("%s is not valid UTF-8", name)
		}
		if bytes.HasPrefix(raw, []byte{0xEF, 0xBB, 0xBF}) {
			t.Fatalf("%s starts with a BOM", name)
		}
		if bytes.ContainsRune(raw, '\r') {
			t.Fatalf("%s contains a CR: the files use LF", name)
		}
	}
}

func TestPlaceholdersAreNumberedFromZero(t *testing.T) {
	for _, name := range []string{chineseFile, englishFile} {
		table := readLang(t, name)
		for id, value := range table {
			indexes, err := placeholderIndexes(value)
			if err != nil {
				t.Errorf("%s: %s: %v", name, id, err)
				continue
			}
			if err := numberedFromZero(indexes); err != nil {
				t.Errorf("%s: %s: %v", name, id, err)
			}
		}
	}
}

// placeholderIndexes 按出现顺序返回 value 里的占位符编号，并拒绝任何不属于
// {数字} 的花括号。
func placeholderIndexes(value string) ([]int, error) {
	matches := placeholderPattern.FindAllStringSubmatchIndex(value, -1)
	indexes := make([]int, 0, len(matches))
	var rest strings.Builder
	last := 0
	for _, match := range matches {
		rest.WriteString(value[last:match[0]])
		last = match[1]
		index, err := strconv.Atoi(value[match[2]:match[3]])
		if err != nil {
			return nil, fmt.Errorf("placeholder %q is not a number", value[match[0]:match[1]])
		}
		indexes = append(indexes, index)
	}
	rest.WriteString(value[last:])
	if strings.ContainsAny(rest.String(), "{}") {
		return nil, fmt.Errorf("illegal braces in %q", value)
	}
	return indexes, nil
}

// numberedFromZero 要求编号去重后正好是 0..n-1：跳号会让实参与文案错位。
func numberedFromZero(indexes []int) error {
	unique := uniqueIndexes(indexes)
	for want, got := range unique {
		if got != want {
			return fmt.Errorf("placeholders are %v, want 0..%d", unique, len(unique)-1)
		}
	}
	return nil
}

// uniqueIndexes 返回去重并升序排列的占位符编号。
func uniqueIndexes(indexes []int) []int {
	seen := make(map[int]bool, len(indexes))
	unique := make([]int, 0, len(indexes))
	for _, index := range indexes {
		if !seen[index] {
			seen[index] = true
			unique = append(unique, index)
		}
	}
	sort.Ints(unique)
	return unique
}

// idsFromSource 从 ids.go 读出 id 到常量名的映射。常量表是清单的唯一引用入口，
// 两个方向都要对得上；从源文件读而不是手写列表，新增条目漏登记时才会失败。
func idsFromSource(t *testing.T) map[string]string {
	t.Helper()
	file, err := parser.ParseFile(token.NewFileSet(), "ids.go", nil, 0)
	if err != nil {
		t.Fatalf("parse ids.go: %v", err)
	}
	ids := make(map[string]string)
	for _, decl := range file.Decls {
		gen, ok := decl.(*ast.GenDecl)
		if !ok || gen.Tok != token.CONST {
			continue
		}
		for _, spec := range gen.Specs {
			value, ok := spec.(*ast.ValueSpec)
			if !ok {
				continue
			}
			for i, name := range value.Names {
				lit, ok := value.Values[i].(*ast.BasicLit)
				if !ok || lit.Kind != token.STRING {
					t.Fatalf("%s is not a string literal", name.Name)
				}
				id, err := strconv.Unquote(lit.Value)
				if err != nil {
					t.Fatalf("%s: %v", name.Name, err)
				}
				if other, duplicate := ids[id]; duplicate {
					t.Fatalf("%s and %s share the id %q", other, name.Name, id)
				}
				ids[id] = name.Name
			}
		}
	}
	if len(ids) == 0 {
		t.Fatal("ids.go declares no constants")
	}
	return ids
}

func TestIDsCoverBothLanguages(t *testing.T) {
	chinese, english := readBothLangs(t)
	ids := idsFromSource(t)
	for id, name := range ids {
		if _, ok := chinese[id]; !ok {
			t.Errorf("zh-cn.lang has no %s (%s)", id, name)
		}
		if _, ok := english[id]; !ok {
			t.Errorf("en-us.lang has no %s (%s)", id, name)
		}
	}
	for id := range chinese {
		if _, ok := ids[id]; !ok {
			t.Errorf("zh-cn.lang: %q is not referenced by a constant in ids.go", id)
		}
	}
}

func TestFormat(t *testing.T) {
	cases := []struct {
		name string
		id   string
		args []any
		want string
	}{
		{
			name: "no placeholder",
			id:   APIPlatformRequired,
			want: "platform 不能为空",
		},
		{
			name: "one placeholder",
			id:   AppNotesTooLong,
			args: []any{64},
			want: "appNotes 最长 64 字符",
		},
		{
			name: "two placeholders",
			id:   AppPackageManifestInvalid,
			args: []any{"version.json", "version \"bad\" is not YYYY.MM.DD-N"},
			want: "包内 version.json 不合法：version \"bad\" is not YYYY.MM.DD-N",
		},
		{
			name: "missing argument keeps the placeholder",
			id:   AppManifestTooLarge,
			args: []any{"version.json"},
			want: "version.json 超过 {1} 字节",
		},
		{
			name: "extra argument is ignored",
			id:   AppRedirectLimit,
			args: []any{5, 6},
			want: "超过 5 次重定向",
		},
		{
			name: "braces in an argument are not expanded again",
			id:   AppClientFileUnreadable,
			args: []any{"{0}"},
			want: "无法读取 appUrl 指向的文件：{0}",
		},
		{
			name: "unknown id is returned as is",
			id:   "no.such.text_id",
			args: []any{1},
			want: "no.such.text_id",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := Format(tc.id, tc.args...); got != tc.want {
				t.Fatalf("Format(%q) = %q, want %q", tc.id, got, tc.want)
			}
		})
	}
}

func TestGet(t *testing.T) {
	if got, want := Get(AppDecompressFailed), "解压更新包失败"; got != want {
		t.Fatalf("Get(%q) = %q, want %q", AppDecompressFailed, got, want)
	}
	if got := Get("no.such.id"); got != "no.such.id" {
		t.Fatalf("Get of an unknown id = %q, want the id itself", got)
	}
}

// TestGetIn pins the language-aware lookup: each language reads its own catalog,
// an unsupported language falls back to the default Chinese, and an unknown id is
// still returned as is.
func TestGetIn(t *testing.T) {
	chinese, english := readBothLangs(t)
	id := APIAppNotesRequiresURL
	if got := GetIn(Chinese, id); got != chinese[id] {
		t.Fatalf("GetIn(Chinese, %q) = %q, want %q", id, got, chinese[id])
	}
	if got := GetIn(English, id); got != english[id] {
		t.Fatalf("GetIn(English, %q) = %q, want %q", id, got, english[id])
	}
	if got := GetIn(Language("fr"), id); got != chinese[id] {
		t.Fatalf("GetIn(fr, %q) = %q, want the Chinese fallback %q", id, got, chinese[id])
	}
	if got := GetIn(English, "no.such.id"); got != "no.such.id" {
		t.Fatalf("GetIn(English, unknown) = %q, want the id itself", got)
	}
	if got := Get(id); got != chinese[id] {
		t.Fatalf("Get(%q) = %q, want the Chinese text %q", id, got, chinese[id])
	}
}

// TestFormatIn pins placeholder expansion on the English template; the Chinese
// one already has its own cases in TestFormat.
func TestFormatIn(t *testing.T) {
	cases := []struct {
		name     string
		language Language
		id       string
		args     []any
		want     string
	}{
		{
			name:     "English one placeholder",
			language: English,
			id:       AppNotesTooLong,
			args:     []any{64},
			want:     "appNotes is at most 64 characters",
		},
		{
			name:     "Chinese still comes from Chinese",
			language: Chinese,
			id:       AppNotesTooLong,
			args:     []any{64},
			want:     "appNotes 最长 64 字符",
		},
		{
			name:     "English missing argument keeps the placeholder",
			language: English,
			id:       AppManifestTooLarge,
			args:     []any{"version.json"},
			want:     "version.json exceeds {1} bytes",
		},
		{
			name:     "unknown id is returned as is",
			language: English,
			id:       "no.such.text_id",
			args:     []any{1},
			want:     "no.such.text_id",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := FormatIn(tc.language, tc.id, tc.args...); got != tc.want {
				t.Fatalf("FormatIn(%q, %q) = %q, want %q", tc.language, tc.id, got, tc.want)
			}
		})
	}
}

// TestErrorRendersInEitherLanguage pins the business-layer contract: the error
// carries the id and the arguments, Error() renders the default Chinese so the
// existing assertions keep reading it, ErrorIn follows the request language, and
// a wrapped cause keeps its errors.Is/As semantics.
func TestErrorRendersInEitherLanguage(t *testing.T) {
	plain := New(AppNotesTooLong, 64)
	if got, want := plain.Error(), "appNotes 最长 64 字符"; got != want {
		t.Fatalf("Error() = %q, want %q", got, want)
	}
	if got, want := plain.ErrorIn(English), "appNotes is at most 64 characters"; got != want {
		t.Fatalf("ErrorIn(English) = %q, want %q", got, want)
	}

	cause := errors.New("bad gzip header")
	wrapped := Wrap(AppDecompressFailed, cause)
	if got, want := wrapped.Error(), "解压更新包失败：bad gzip header"; got != want {
		t.Fatalf("Error() = %q, want %q", got, want)
	}
	if got, want := wrapped.ErrorIn(English), "failed to decompress the update package: bad gzip header"; got != want {
		t.Fatalf("ErrorIn(English) = %q, want %q", got, want)
	}
	if !errors.Is(wrapped, cause) {
		t.Fatal("Wrap lost the errors.Is chain")
	}

	// 嵌套的文案实参按同一语言渲染：外层展开时不能把内层叫回中文。
	nested := New(AppServiceInvalid, 1, 2, New(AppServiceIDInvalid))
	if got, want := nested.ErrorIn(English), "service list group 1 entry 2: id must be 1-32 lowercase letters, digits or hyphens"; got != want {
		t.Fatalf("ErrorIn(English) = %q, want %q", got, want)
	}

	if got, want := New("no.such.id").ErrorIn(English), "no.such.id"; got != want {
		t.Fatalf("unknown id = %q, want the id itself", got)
	}

	// 服务日志固定英文，与请求语言无关。
	if got, want := wrapped.LogValue().String(), "failed to decompress the update package: bad gzip header"; got != want {
		t.Fatalf("LogValue() = %q, want %q", got, want)
	}
}

func TestParse(t *testing.T) {
	cases := []struct {
		name    string
		src     string
		want    map[string]string
		wantErr string
	}{
		{name: "empty object", src: "{}", want: map[string]string{}},
		{
			name: "whitespace and newlines",
			src:  "{\n    \"api.text.one\": \"值\"\n}\n",
			want: map[string]string{"api.text.one": "值"},
		},
		{
			name: "inner spaces are kept",
			src:  `{"api.text.one": "值 = 值  值"}`,
			want: map[string]string{"api.text.one": "值 = 值  值"},
		},
		{
			name: "log class is allowed",
			src:  `{"api.log.one": "值"}`,
			want: map[string]string{"api.log.one": "值"},
		},
		{name: "not JSON", src: "api.text.one = 值\n", wantErr: "invalid character"},
		{name: "not an object", src: `["api.text.one"]`, wantErr: "not a JSON object"},
		{name: "value is not a string", src: `{"api.text.one": 1}`, wantErr: "cannot unmarshal"},
		{name: "empty value", src: `{"api.text.one": ""}`, wantErr: "api.text.one has an empty value"},
		{name: "duplicate key", src: `{"api.text.one": "a", "api.text.one": "b"}`, wantErr: "duplicate key api.text.one"},
		{name: "uppercase in key", src: `{"api.text.One": "值"}`, wantErr: "outside [a-z0-9_.]"},
		{name: "dash in key", src: `{"api.text.one-two": "值"}`, wantErr: "outside [a-z0-9_.]"},
		{name: "two segments", src: `{"api.text": "值"}`, wantErr: "<package>.<class>.<name>"},
		{name: "empty segment", src: `{"api..one": "值"}`, wantErr: "<package>.<class>.<name>"},
		{name: "unknown class", src: `{"api.txt.one": "值"}`, wantErr: "has class \"txt\""},
		{name: "trailing data", src: `{} {}`, wantErr: "unexpected data after the JSON object"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got, err := parse("test.lang", tc.src)
			if tc.wantErr != "" {
				if err == nil {
					t.Fatalf("parse succeeded, want an error containing %q", tc.wantErr)
				}
				if !strings.Contains(err.Error(), tc.wantErr) {
					t.Fatalf("parse error = %q, want it to contain %q", err, tc.wantErr)
				}
				return
			}
			if err != nil {
				t.Fatalf("parse: %v", err)
			}
			if !reflect.DeepEqual(got, tc.want) {
				t.Fatalf("parse = %v, want %v", got, tc.want)
			}
		})
	}
}
