package api_test

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"testing"

	"mesh-server/internal/testenv"
	"mesh-server/logbuf"
)

type logsResponse struct {
	Lines []string `json:"lines"`
}

func listLogs(t *testing.T, env *testenv.Env, query string) logsResponse {
	t.Helper()
	path := "/api/admin/logs"
	if query != "" {
		path += "?" + query
	}
	res, body := env.Do("GET", path, nil)
	if res.StatusCode != http.StatusOK {
		t.Fatalf("GET %s = %d, want 200: %s", path, res.StatusCode, body)
	}
	var out logsResponse
	if err := json.Unmarshal(body, &out); err != nil {
		t.Fatalf("decode logs: %v (%s)", err, body)
	}
	return out
}

func TestLogsAreServedOldestFirst(t *testing.T) {
	logs := logbuf.New(1024)
	env := testenv.New(t, testenv.WithLogs(logs))
	if _, err := logs.Write([]byte("{\"msg\":\"one\"}\n{\"msg\":\"two\"}\n")); err != nil {
		t.Fatalf("fill logs: %v", err)
	}

	got := listLogs(t, env, "")
	if len(got.Lines) != 2 || got.Lines[0] != `{"msg":"one"}` || got.Lines[1] != `{"msg":"two"}` {
		t.Fatalf("lines = %q", got.Lines)
	}
}

func TestLogsRespectLimit(t *testing.T) {
	logs := logbuf.New(1024)
	env := testenv.New(t, testenv.WithLogs(logs))
	for i := 0; i < 10; i++ {
		_, _ = fmt.Fprintf(logs, "line %d\n", i)
	}

	got := listLogs(t, env, "limit=3")
	if len(got.Lines) != 3 || got.Lines[0] != "line 7" || got.Lines[2] != "line 9" {
		t.Fatalf("limit=3 = %q", got.Lines)
	}
	got = listLogs(t, env, "limit=500")
	if len(got.Lines) != 10 {
		t.Fatalf("limit=500 returned %d lines", len(got.Lines))
	}
}

func TestLogsRejectInvalidLimit(t *testing.T) {
	env := testenv.New(t)
	for _, query := range []string{"limit=0", "limit=-1", "limit=501", "limit=abc", "limit=1.5"} {
		res, body := env.Do("GET", "/api/admin/logs?"+query, nil)
		if res.StatusCode != http.StatusBadRequest {
			t.Fatalf("%s = %d, want 400: %s", query, res.StatusCode, body)
		}
		if !strings.Contains(string(body), "invalid_argument") {
			t.Fatalf("%s body = %s", query, body)
		}
	}
}

func TestLogsWithoutBufferAnswerEmptyList(t *testing.T) {
	env := testenv.New(t)
	res, body := env.Do("GET", "/api/admin/logs", nil)
	if res.StatusCode != http.StatusOK {
		t.Fatalf("status = %d, want 200: %s", res.StatusCode, body)
	}
	if !strings.Contains(string(body), `"lines":[]`) {
		t.Fatalf("body = %s, want an empty array", body)
	}
}

func TestLogsRequireBearer(t *testing.T) {
	env := testenv.New(t, testenv.WithoutLogin())
	res, body := env.Do("GET", "/api/admin/logs", nil)
	if res.StatusCode != http.StatusUnauthorized {
		t.Fatalf("status = %d, want 401: %s", res.StatusCode, body)
	}
}
