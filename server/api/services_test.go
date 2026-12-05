package api_test

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"mesh-server/internal/testenv"
)

func servicesExampleBody() map[string]any {
	return map[string]any{
		"groups": []map[string]any{
			{"category": "游戏服务器", "services": []map[string]string{
				{"id": "csgo", "name": "CSGO", "protocol": "a2s", "address": "10.0.0.9:27015", "action": "copy"},
			}},
			{"category": "网站", "services": []map[string]string{
				{"id": "mcskin", "name": "MC 皮肤", "protocol": "http", "address": "https://example.com/", "action": "open"},
			}},
		},
	}
}

// serviceCount 是清单里的条目总数，跨组累加。
func serviceCount(list servicesDelivery) int {
	total := 0
	for _, group := range list.Groups {
		total += len(group.Services)
	}
	return total
}

func decodeServices(t *testing.T, data []byte) servicesDelivery {
	t.Helper()
	var out servicesDelivery
	if err := json.Unmarshal(data, &out); err != nil {
		t.Fatalf("decode services: %v (%s)", err, data)
	}
	return out
}

func failureOf(t *testing.T, data []byte) (code, detail string) {
	t.Helper()
	var failure struct {
		Code   string `json:"code"`
		Detail string `json:"detail"`
	}
	if err := json.Unmarshal(data, &failure); err != nil {
		t.Fatalf("decode error body: %v (%s)", err, data)
	}
	return failure.Code, failure.Detail
}

func TestServicesAdminAPI(t *testing.T) {
	env := testenv.New(t)

	res, data := env.Do("GET", "/api/admin/services", nil)
	if res.StatusCode != http.StatusOK {
		t.Fatalf("GET services = %d (%s), want 200", res.StatusCode, data)
	}
	if !strings.Contains(string(data), `"groups":[]`) {
		t.Fatalf("empty list = %s, want an empty array", data)
	}
	if empty := decodeServices(t, data); empty.Hash != "" || len(empty.Groups) != 0 {
		t.Fatalf("empty list = %+v", empty)
	}

	res, data = env.Do("PUT", "/api/admin/services", servicesExampleBody())
	if res.StatusCode != http.StatusOK {
		t.Fatalf("PUT services = %d (%s), want 200", res.StatusCode, data)
	}
	saved := decodeServices(t, data)
	if saved.Hash == "" || len(saved.Groups) != 2 || serviceCount(saved) != 2 {
		t.Fatalf("saved services = %+v", saved)
	}
	if saved.Groups[0].Category != "游戏服务器" || saved.Groups[0].Services[0].ID != "csgo" {
		t.Fatalf("saved first group = %+v", saved.Groups[0])
	}
	if _, err := os.Stat(filepath.Join(env.DataDir, "services.json")); err != nil {
		t.Fatalf("services.json missing: %v", err)
	}

	res, data = env.Do("GET", "/api/admin/services", nil)
	if got := decodeServices(t, data); res.StatusCode != http.StatusOK || got.Hash != saved.Hash || serviceCount(got) != 2 {
		t.Fatalf("GET after PUT = %d (%+v)", res.StatusCode, got)
	}

	res, data = env.Do("PUT", "/api/admin/services", map[string]any{"groups": []map[string]any{}})
	if res.StatusCode != http.StatusOK {
		t.Fatalf("clear services = %d (%s), want 200", res.StatusCode, data)
	}
	if cleared := decodeServices(t, data); cleared.Hash != "" || len(cleared.Groups) != 0 {
		t.Fatalf("cleared services = %+v", cleared)
	}
	if _, err := os.Stat(filepath.Join(env.DataDir, "services.json")); !os.IsNotExist(err) {
		t.Fatalf("services.json still exists after clearing: %v", err)
	}
}

func TestServicesAdminRejects(t *testing.T) {
	env := testenv.New(t)
	cases := []struct {
		name   string
		body   any
		code   string
		detail string
	}{
		{
			"bad protocol",
			map[string]any{"groups": []map[string]any{{"category": "游戏", "services": []map[string]string{{"id": "x", "name": "n", "protocol": "udp", "address": "1.2.3.4:1", "action": "copy"}}}}},
			"invalid_service",
			"第 1 组第 1 条",
		},
		{
			"empty category",
			map[string]any{"groups": []map[string]any{{"category": " ", "services": []map[string]string{{"id": "x", "name": "n", "protocol": "tcp", "address": "1.2.3.4:1", "action": "copy"}}}}},
			"invalid_service",
			"分类名不能为空",
		},
		{
			"empty group",
			map[string]any{"groups": []map[string]any{{"category": "游戏", "services": []map[string]string{}}}},
			"invalid_service",
			"services 至少要有 1 条",
		},
		{"missing array", map[string]any{}, "invalid_request", ""},
		{"undeclared field", map[string]any{"groups": []map[string]any{}, "extra": 1}, "invalid_request", ""},
	}
	for _, test := range cases {
		t.Run(test.name, func(t *testing.T) {
			res, data := env.Do("PUT", "/api/admin/services", test.body)
			if res.StatusCode != http.StatusBadRequest {
				t.Fatalf("PUT = %d (%s), want 400", res.StatusCode, data)
			}
			code, detail := failureOf(t, data)
			if code != test.code {
				t.Fatalf("code = %q, want %q (%s)", code, test.code, data)
			}
			if test.detail != "" && !strings.Contains(detail, test.detail) {
				t.Fatalf("detail = %q, want it to name %q", detail, test.detail)
			}
		})
	}
}

// heartbeatWithServices sends the signed heartbeat plus the unsigned servicesHash.
// It rewrites the JSON body after signing: the hash is not part of the signature
// text, so the signature still covers every signed field unchanged.
func heartbeatWithServices(t *testing.T, env *testenv.Env, dev signedDevice, nonces *int64, configHash, appVersion, servicesHash string) (*http.Response, []byte) {
	t.Helper()
	raw := heartbeatBody(t, dev, env.Clock.Now().Unix(), newNonce(nonces), configHash, appVersion)
	var fields map[string]string
	if err := json.Unmarshal(raw, &fields); err != nil {
		t.Fatalf("decode heartbeat body: %v", err)
	}
	fields["servicesHash"] = servicesHash
	encoded, err := json.Marshal(fields)
	if err != nil {
		t.Fatalf("encode heartbeat body: %v", err)
	}
	return signed(t, env, "POST", "/api/v1/heartbeat", encoded, nil)
}

func TestHeartbeatServices(t *testing.T) {
	env := testenv.New(t)
	var nonces int64
	dev := provisionDevice(t, env, "laptop", testTOML)
	decode := func(data []byte) heartbeatResponse {
		t.Helper()
		var out heartbeatResponse
		if err := json.Unmarshal(data, &out); err != nil {
			t.Fatalf("decode heartbeat: %v", err)
		}
		return out
	}

	// 没有清单、请求也没报 hash：什么都不下发。
	res, data := heartbeat(t, env, dev, &nonces, dev.configHash, "")
	if res.StatusCode != http.StatusOK {
		t.Fatalf("heartbeat = %d (%s), want 200", res.StatusCode, data)
	}
	if got := decode(data); got.Update != nil {
		t.Fatalf("heartbeat with no list = %s, want no update", data)
	}

	if res, data := env.Do("PUT", "/api/admin/services", servicesExampleBody()); res.StatusCode != http.StatusOK {
		t.Fatalf("PUT services = %d (%s)", res.StatusCode, data)
	}
	res, data = heartbeatWithServices(t, env, dev, &nonces, dev.configHash, "", "")
	got := decode(data)
	if got.Update == nil || got.Update.Services == nil {
		t.Fatalf("heartbeat = %s, want update.services", data)
	}
	list := *got.Update.Services
	if list.Hash == "" || len(list.Groups) != 2 || list.Groups[0].Services[0].ID != "csgo" {
		t.Fatalf("update.services = %+v", list)
	}

	// 报上同一份 hash：客户端已经持有，这一轮不再重发。
	res, data = heartbeatWithServices(t, env, dev, &nonces, dev.configHash, "", list.Hash)
	if got := decode(data); got.Update != nil {
		t.Fatalf("heartbeat with the current hash = %s, want no update", data)
	}

	// 清单被清空：报旧 hash 的客户端收到空数组，从而清空本地那一份。
	if res, data := env.Do("PUT", "/api/admin/services", map[string]any{"groups": []map[string]any{}}); res.StatusCode != http.StatusOK {
		t.Fatalf("clear services = %d (%s)", res.StatusCode, data)
	}
	res, data = heartbeatWithServices(t, env, dev, &nonces, dev.configHash, "", list.Hash)
	got = decode(data)
	if got.Update == nil || got.Update.Services == nil {
		t.Fatalf("heartbeat after clearing = %s, want update.services", data)
	}
	if got.Update.Services.Hash != "" || len(got.Update.Services.Groups) != 0 {
		t.Fatalf("cleared update.services = %+v", got.Update.Services)
	}

	// hash 形状不对：按坏请求拒绝，不静默接受。
	res, data = heartbeatWithServices(t, env, dev, &nonces, dev.configHash, "", strings.Repeat("a", 65))
	if res.StatusCode != http.StatusBadRequest {
		t.Fatalf("oversized servicesHash = %d (%s), want 400", res.StatusCode, data)
	}
}
