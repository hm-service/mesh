package api

import (
	"net/http"
	"net/http/httptest"
	"testing"

	"mesh-server/text"
)

// TestNegotiateLanguage pins the negotiation the control plane documents: q wins
// over order, a tie keeps the client order, q=0 refuses, and anything unmatched
// answers in the default Chinese.
func TestNegotiateLanguage(t *testing.T) {
	cases := []struct {
		header string
		want   text.Language
	}{
		{"", text.Chinese},
		{"zh-CN,zh;q=0.9,en;q=0.8", text.Chinese},
		{"en-US,en;q=0.9", text.English},
		{"EN", text.English},
		{"zh-Hans-CN", text.Chinese},
		{"fr-FR,de;q=0.8", text.Chinese},
		{"fr, en;q=0.4", text.English},
		{"en;q=0.5, zh;q=0.9", text.Chinese},
		{"en;q=0.9, zh;q=0.9", text.English},
		{"en;q=0, zh;q=0.1", text.Chinese},
		{"en;q=0", text.Chinese},
		{"*", text.Chinese},
		{"de, *;q=0.5", text.Chinese},
		{"en;q=abc, zh;q=0.2", text.Chinese},
		{"en;q=1.5", text.Chinese},
	}
	for _, tc := range cases {
		t.Run(tc.header, func(t *testing.T) {
			if got := negotiateLanguage(tc.header); got != tc.want {
				t.Fatalf("negotiateLanguage(%q) = %q, want %q", tc.header, got, tc.want)
			}
		})
	}
}

// TestWithLanguageSetsHeadersOnEveryStatus pins the middleware contract: the two
// headers are set once, before the handler runs, so a 2xx, a 4xx and a 5xx all
// carry them, and the handler sees the negotiated language on the request.
func TestWithLanguageSetsHeadersOnEveryStatus(t *testing.T) {
	for _, status := range []int{http.StatusOK, http.StatusBadRequest, http.StatusInternalServerError} {
		t.Run(http.StatusText(status), func(t *testing.T) {
			var seen text.Language
			handler := withLanguage(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				seen = requestLanguage(r)
				w.WriteHeader(status)
			}))
			recorder := httptest.NewRecorder()
			request := httptest.NewRequest(http.MethodGet, "/", nil)
			request.Header.Set("Accept-Language", "en-GB,en;q=0.9")
			handler.ServeHTTP(recorder, request)

			if recorder.Code != status {
				t.Fatalf("status = %d, want %d", recorder.Code, status)
			}
			if got := recorder.Header().Get("Content-Language"); got != string(text.English) {
				t.Fatalf("Content-Language = %q, want %q", got, text.English)
			}
			if got := recorder.Header().Values("Vary"); len(got) != 1 || got[0] != "Accept-Language" {
				t.Fatalf("Vary = %v, want [Accept-Language]", got)
			}
			if seen != text.English {
				t.Fatalf("handler saw language %q, want %q", seen, text.English)
			}
		})
	}
}

// TestRequestLanguageWithoutMiddleware pins the fallback: a handler reached
// without the middleware still answers in the default language.
func TestRequestLanguageWithoutMiddleware(t *testing.T) {
	request := httptest.NewRequest(http.MethodGet, "/", nil)
	request.Header.Set("Accept-Language", "en")
	if got := requestLanguage(request); got != text.DefaultLanguage {
		t.Fatalf("requestLanguage = %q, want the default %q", got, text.DefaultLanguage)
	}
}
