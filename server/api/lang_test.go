package api_test

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"strings"
	"testing"

	"mesh-server/internal/testenv"
)

// sendWithLanguage performs one request carrying an Accept-Language header. It
// mirrors testenv.Do but lets the test choose the header, which is the input the
// negotiation reads.
func sendWithLanguage(t *testing.T, env *testenv.Env, method, path, accept string, body any) (*http.Response, []byte) {
	t.Helper()
	var reader io.Reader
	if body != nil {
		raw, err := json.Marshal(body)
		if err != nil {
			t.Fatalf("marshal %s %s body: %v", method, path, err)
		}
		reader = bytes.NewReader(raw)
	}
	base := env.Admin.URL
	if strings.HasPrefix(path, "/api/v1/") || path == "/livez" || path == "/readyz" {
		base = env.Server.URL
	}
	request, err := http.NewRequest(method, base+path, reader)
	if err != nil {
		t.Fatalf("build %s %s: %v", method, path, err)
	}
	if body != nil {
		request.Header.Set("Content-Type", "application/json")
	}
	if accept != "" {
		request.Header.Set("Accept-Language", accept)
	}
	if credential := env.Credential(); credential != "" {
		request.Header.Set("Authorization", "Bearer "+credential)
	}
	return env.Send(request)
}

// publishWithoutURL is rejected by the API layer before any package is fetched:
// appNotes belongs to the client package, so it needs appUrl. The detail is one
// of the strings the HTTP layer localises.
func publishWithoutURL() map[string]string {
	return map[string]string{"platform": "linux/amd64", "appNotes": "备注"}
}

// TestAcceptLanguageSelectsDetailLanguage pins requirement 4 for the detail text:
// Chinese, English, the header-less default, and the q values that decide
// between them.
func TestAcceptLanguageSelectsDetailLanguage(t *testing.T) {
	env := testenv.New(t)
	cases := []struct {
		name         string
		accept       string
		wantLanguage string
		wantDetail   string
	}{
		{"no header defaults to Chinese", "", "zh-cn", "appNotes 必须与 appUrl 一起给出"},
		{"Chinese", "zh-CN,zh;q=0.9", "zh-cn", "appNotes 必须与 appUrl 一起给出"},
		{"English", "en-US,en;q=0.9", "en-us", "appNotes must be given together with appUrl"},
		{"unsupported falls back to Chinese", "fr-FR,de;q=0.8", "zh-cn", "appNotes 必须与 appUrl 一起给出"},
		{"q value wins over order", "zh;q=0.2, en;q=0.9", "en-us", "appNotes must be given together with appUrl"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			res, data := sendWithLanguage(t, env, http.MethodPut, "/api/admin/releases", tc.accept, publishWithoutURL())
			if res.StatusCode != http.StatusBadRequest {
				t.Fatalf("PUT = %d, want 400: %s", res.StatusCode, data)
			}
			var out struct {
				Code   string `json:"code"`
				Detail string `json:"detail"`
			}
			if err := json.Unmarshal(data, &out); err != nil {
				t.Fatalf("decode: %v (%s)", err, data)
			}
			if out.Code != "invalid_argument" {
				t.Fatalf("code = %q, want invalid_argument (%s)", out.Code, data)
			}
			if !strings.Contains(out.Detail, tc.wantDetail) {
				t.Fatalf("detail = %q, want it to contain %q", out.Detail, tc.wantDetail)
			}
			if got := res.Header.Get("Content-Language"); got != tc.wantLanguage {
				t.Fatalf("Content-Language = %q, want %q", got, tc.wantLanguage)
			}
			if !hasVaryAcceptLanguage(res) {
				t.Fatalf("Vary = %v, want it to name Accept-Language", res.Header.Values("Vary"))
			}
		})
	}
}

// TestBusinessErrorDetailFollowsLanguage pins the split between the layers: the
// business layer returns a text id plus its arguments, and the one HTTP outlet
// renders it in the request's language. The service list message also nests
// another id as an argument, so a shallow translation that only rewrites the
// outer template shows up here.
func TestBusinessErrorDetailFollowsLanguage(t *testing.T) {
	env := testenv.New(t)
	badServices := map[string]any{"groups": []map[string]any{{
		"category": "游戏",
		"services": []map[string]string{
			{"id": "x", "name": "n", "protocol": "udp", "address": "1.2.3.4:1", "action": "copy"},
		},
	}}}
	cases := []struct {
		name       string
		method     string
		path       string
		body       any
		accept     string
		wantCode   string
		wantDetail string
	}{
		{
			name: "platform Chinese", method: http.MethodDelete, path: "/api/admin/releases/not-a-platform",
			accept: "zh-CN,zh;q=0.9", wantCode: "invalid_argument",
			wantDetail: "platform 必须是 GOOS/GOARCH 形式",
		},
		{
			name: "platform English", method: http.MethodDelete, path: "/api/admin/releases/not-a-platform",
			accept: "en-US,en;q=0.9", wantCode: "invalid_argument",
			wantDetail: "platform must be in GOOS/GOARCH form",
		},
		{
			name: "nested message Chinese", method: http.MethodPut, path: "/api/admin/services",
			body: badServices, accept: "", wantCode: "invalid_service",
			wantDetail: "服务清单第 1 组第 1 条：协议必须是",
		},
		{
			name: "nested message English", method: http.MethodPut, path: "/api/admin/services",
			body: badServices, accept: "en", wantCode: "invalid_service",
			wantDetail: "service list group 1 entry 1: protocol must be",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			res, data := sendWithLanguage(t, env, tc.method, tc.path, tc.accept, tc.body)
			if res.StatusCode != http.StatusBadRequest {
				t.Fatalf("%s %s = %d, want 400: %s", tc.method, tc.path, res.StatusCode, data)
			}
			var out struct {
				Code   string `json:"code"`
				Detail string `json:"detail"`
			}
			if err := json.Unmarshal(data, &out); err != nil {
				t.Fatalf("decode: %v (%s)", err, data)
			}
			if out.Code != tc.wantCode {
				t.Fatalf("code = %q, want %q (%s)", out.Code, tc.wantCode, data)
			}
			if !strings.Contains(out.Detail, tc.wantDetail) {
				t.Fatalf("detail = %q, want it to contain %q", out.Detail, tc.wantDetail)
			}
		})
	}
}

// TestLanguageHeadersOnEveryAnswer pins requirement 2 on the real handlers: the
// middleware sets the two headers before routing, so a success, a miss, a login
// failure and a device rejection all carry them.
func TestLanguageHeadersOnEveryAnswer(t *testing.T) {
	env := testenv.New(t)
	cases := []struct {
		name         string
		method       string
		path         string
		accept       string
		body         any
		wantStatus   int
		wantLanguage string
	}{
		{"admin success", http.MethodGet, "/api/admin/template", "en-US,en;q=0.9", nil, http.StatusOK, "en-us"},
		{"admin success without a header", http.MethodGet, "/api/admin/template", "", nil, http.StatusOK, "zh-cn"},
		{"admin miss", http.MethodGet, "/api/admin/missing", "en", nil, http.StatusNotFound, "en-us"},
		{"login failure", http.MethodPost, "/api/auth", "en", map[string]string{"token": "wrong"}, http.StatusUnauthorized, "en-us"},
		{"device rejection", http.MethodPost, "/api/v1/heartbeat", "en", "not a heartbeat", http.StatusBadRequest, "en-us"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			res, data := sendWithLanguage(t, env, tc.method, tc.path, tc.accept, tc.body)
			if res.StatusCode != tc.wantStatus {
				t.Fatalf("%s %s = %d, want %d: %s", tc.method, tc.path, res.StatusCode, tc.wantStatus, data)
			}
			if got := res.Header.Get("Content-Language"); got != tc.wantLanguage {
				t.Fatalf("Content-Language = %q, want %q", got, tc.wantLanguage)
			}
			if !hasVaryAcceptLanguage(res) {
				t.Fatalf("Vary = %v, want it to name Accept-Language", res.Header.Values("Vary"))
			}
		})
	}
}

func hasVaryAcceptLanguage(res *http.Response) bool {
	for _, value := range res.Header.Values("Vary") {
		for _, field := range strings.Split(value, ",") {
			if strings.EqualFold(strings.TrimSpace(field), "Accept-Language") {
				return true
			}
		}
	}
	return false
}
